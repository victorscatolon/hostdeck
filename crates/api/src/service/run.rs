//! Runs the requests of a collection one after the other.
use super::send::{Context, Flight, Turn, cut, failure, lock};
use super::{Api, blocking};
use crate::data::{self, Row};
use crate::index::{Node, method};
use crate::report::{self, Report};
use hostdeck_core::api::*;
use hostdeck_core::{Error, Result};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;

const MAX_ITERATIONS: u32 = 10_000;
/// Requests of one iteration, for one with `setNextRequest`: a chain that goes back a few times is
/// normal, one that does not end is not.
const ROUNDS: usize = 100;
const MIN_STEPS: usize = 1000;
/// Reports kept.
const REPORTS: usize = 5;
/// Steps kept in a report.
const REPORT_STEPS: usize = 50_000;
/// Text of a body that goes with each step. The rest is read with the id of the response.
const STEP_TEXT: usize = 64 << 10;

struct Planned {
    id: String,
    name: String,
    folder: String,
}

struct Plan {
    requests: Vec<Planned>,
    collection: String,
    environment: String,
}

/// Where the run goes after a request.
enum Next {
    At(usize),
    Iteration,
}

fn next(plan: &Plan, at: usize, asked: Option<Option<String>>) -> Next {
    match asked {
        None => Next::At(at + 1),
        Some(None) => Next::Iteration,
        Some(Some(target)) => {
            let find = |f: &dyn Fn(&Planned) -> bool| plan.requests.iter().position(f);
            // As in Postman, one that is not in the run ends the iteration.
            find(&|r| r.id == target)
                .or_else(|| find(&|r| r.name == target))
                .map_or(Next::Iteration, Next::At)
        }
    }
}

fn failed(step: &ApiResult) -> bool {
    let broken = step.failure.is_some() || !step.script_errors.is_empty();
    broken || step.tests.iter().any(|t| t.status == ApiTestStatus::Failed)
}

impl Api {
    async fn plan(&self, options: &ApiRunOptions) -> Result<Plan> {
        self.read(|index| {
            let shelf = index.shelf(&options.collection_id)?;
            let mut chosen: HashSet<&str> = HashSet::new();
            let mut nodes: Vec<Node<'_>> = Vec::new();
            for item in &options.items {
                if item.folder {
                    shelf.folder(&item.id)?;
                    nodes.extend(shelf.walk(Some(&item.id)));
                } else {
                    shelf.request(&item.id)?;
                    chosen.insert(&item.id);
                }
            }
            chosen.extend(nodes.iter().map(Node::id));
            let mut requests = Vec::new();
            for node in shelf.walk(None) {
                if let Node::Request(request) = node
                    // The others are conversations, which have no end of their own.
                    && request.kind == ApiRequestKind::Http
                    && (options.items.is_empty() || chosen.contains(request.id.as_str()))
                {
                    requests.push(Planned {
                        id: request.id.clone(),
                        name: request.name.clone(),
                        folder: shelf.place(request.folder_id.as_deref()),
                    });
                }
            }
            if requests.is_empty() {
                return Err(
                    Error::invalid("there are no requests to run").with_detail("noRequests")
                );
            }
            let environment = match &options.environment_id {
                Some(id) => {
                    let found = index.environments.get(id);
                    let found = found.ok_or_else(|| Error::not_found("environment"))?;
                    found.name.clone()
                }
                None => String::new(),
            };
            Ok(Plan {
                requests,
                collection: shelf.collection()?.name.clone(),
                environment,
            })
        })
        .await
    }

    /// Resolves at the end, also when it is cancelled. The saved requests are run, not the drafts.
    pub async fn run(
        &self,
        options: ApiRunOptions,
        event: &(dyn Fn(ApiRunEvent) + Send + Sync),
        cancel: &CancellationToken,
    ) -> Result<ApiRunSummary> {
        let plan = self.plan(&options).await?;
        let locked = self.until_locked();
        let rows: Vec<Row> = match &options.data_path {
            Some(path) => {
                let path = PathBuf::from(path);
                blocking(move || data::read(&path)).await?
            }
            None => Vec::new(),
        };
        let iterations = match options.iterations {
            0 => u32::try_from(rows.len().max(1)).unwrap_or(MAX_ITERATIONS),
            n => n,
        }
        .min(MAX_ITERATIONS);
        let flight = Flight::new(
            self,
            &options.collection_id,
            options.environment_id.as_deref(),
            options.host_id.as_deref(),
            cancel.clone(),
        )
        .await?;
        let mut summary = ApiRunSummary {
            id: hostdeck_core::new_id(),
            ..ApiRunSummary::default()
        };
        let mut steps: Vec<ApiRunStep> = Vec::new();
        let started = Instant::now();
        let started_at = self.0.store.now();
        let mut answered = 0.0;
        let mut answers = 0u32;
        event(ApiRunEvent::Started {
            total: (plan.requests.len() as u32).saturating_mul(iterations),
            iterations,
        });
        let limit = MIN_STEPS.max(plan.requests.len() * ROUNDS);
        'run: for iteration in 0..iterations {
            if let Some(row) = rows.get(iteration as usize).or(rows.last()) {
                flight.set_data(row.clone());
            }
            summary.iterations = iteration + 1;
            let mut at = 0;
            let mut done = 0;
            while let Some(planned) = plan.requests.get(at) {
                if (iteration > 0 || done > 0) && options.delay_ms > 0 {
                    let delay = Duration::from_millis(options.delay_ms.into());
                    tokio::select! {
                        () = tokio::time::sleep(delay) => {}
                        () = cancel.cancelled() => {}
                        () = locked.cancelled() => {}
                    }
                }
                if cancel.is_cancelled() || locked.is_cancelled() || !self.0.store.is_unlocked() {
                    summary.cancelled = true;
                    break 'run;
                }
                event(ApiRunEvent::Running {
                    iteration,
                    request_id: planned.id.clone(),
                    name: planned.name.clone(),
                });
                done += 1;
                let turn = Turn {
                    iteration,
                    iterations,
                };
                flight.restart_count();
                let (mut result, asked, verb) =
                    self.run_one(&flight, &options, planned, turn).await;
                if done >= limit {
                    result.script_errors.push(ApiScriptError {
                        stage: ApiScriptStage::Test,
                        origin: planned.name.clone(),
                        message: format!(
                            "stopped after {limit} requests: setNextRequest goes round in circles"
                        ),
                        ..ApiScriptError::default()
                    });
                }
                let interrupted = cancel.is_cancelled() && result.response.is_none();
                summary.requests += 1;
                if !interrupted && (result.failure.is_some() || !result.script_errors.is_empty()) {
                    summary.failed_requests += 1;
                }
                for test in &result.tests {
                    match test.status {
                        ApiTestStatus::Passed => summary.passed += 1,
                        ApiTestStatus::Failed => summary.failed += 1,
                        ApiTestStatus::Skipped => summary.skipped += 1,
                    }
                }
                if let Some(response) = &mut result.response {
                    answered += response.timings.total;
                    answers += 1;
                    if let Some(text) = &mut response.text {
                        response.text_truncated |= cut(text, STEP_TEXT);
                    }
                }
                let stop = done >= limit || (options.stop_on_failure && failed(&result));
                let mut step = ApiRunStep {
                    iteration,
                    request_id: planned.id.clone(),
                    name: planned.name.clone(),
                    folder: planned.folder.clone(),
                    method: verb,
                    result,
                };
                event(ApiRunEvent::Step { step: step.clone() });
                if steps.len() < REPORT_STEPS {
                    if let Some(response) = &mut step.result.response {
                        response.text = None;
                        response.tls = None;
                    }
                    step.result.logs.clear();
                    steps.push(step);
                }
                if stop {
                    break 'run;
                }
                match next(&plan, at, asked) {
                    Next::At(next) => at = next,
                    Next::Iteration => break,
                }
            }
        }
        summary.cancelled |= cancel.is_cancelled();
        summary.elapsed_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
        summary.average_ms = if answers > 0 {
            answered / f64::from(answers)
        } else {
            0.0
        };
        if options.keep_variables
            && let Err(e) = flight.keep_changes().await
        {
            tracing::warn!(code = ?e.code, "variables of a run were not saved");
        }
        self.save_cookies(&options.collection_id).await;
        if self.0.store.is_unlocked() {
            let mut reports = lock(&self.0.reports);
            reports.push_back(std::sync::Arc::new(Report {
                name: plan.collection,
                environment: plan.environment,
                started: started_at,
                summary: summary.clone(),
                steps,
            }));
            while reports.len() > REPORTS {
                reports.pop_front();
            }
        }
        event(ApiRunEvent::Finished {
            summary: summary.clone(),
        });
        Ok(summary)
    }

    /// Reads the request again each time: it may have been edited since the run started.
    async fn run_one(
        &self,
        flight: &Flight,
        options: &ApiRunOptions,
        planned: &Planned,
        turn: Turn,
    ) -> (ApiResult, Option<Option<String>>, String) {
        let context = self
            .read(|index| {
                let shelf = index.shelf(&options.collection_id)?;
                let request = shelf.request(&planned.id)?.as_ref().clone();
                Context::new(index, shelf, request, options.environment_id.as_deref())
            })
            .await;
        match context {
            Ok(context) => {
                let verb = method(&context.request).to_owned();
                let sent = flight.send(context, turn, &hostdeck_http::Quiet).await;
                (sent.result, sent.next, verb)
            }
            Err(e) => {
                let result = ApiResult {
                    failure: Some(failure(ApiPhase::Preparing, e)),
                    ..ApiResult::default()
                };
                (result, None, String::new())
            }
        }
    }

    pub async fn run_report(&self, id: &str, path: &Path, format: ApiReportFormat) -> Result<()> {
        self.ready().await?;
        let report = {
            let reports = lock(&self.0.reports);
            let found = reports.iter().find(|r| r.summary.id == id).cloned();
            found.ok_or_else(|| Error::not_found("run"))?
        };
        let path = path.to_path_buf();
        blocking(move || {
            let data = match format {
                ApiReportFormat::Json => report::json(&report)?,
                ApiReportFormat::Junit => report::junit(&report),
            };
            crate::disk::write(&path, &data)
        })
        .await
    }
}

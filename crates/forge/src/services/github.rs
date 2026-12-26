//! GitHub, of the site and of a company, through GraphQL. REST only for what GraphQL does not have:
//! logs, running jobs again, notifications and what the token may do.
use crate::service::{AccountConfig, Forge};
use crate::text::job_log;
use crate::value::{count, flag, id, list, some_text, text, time};
use async_trait::async_trait;
use portopus_client::{Auth, Http, HttpOptions, segment};
use portopus_core::forge::*;
use portopus_core::{Error, ErrorCode, Result, Secret};
use serde_json::{Value, json};
use tokio::sync::OnceCell;
use url::Url;

const PAGE: u32 = 30;
/// Pages of the user's own pulls: beyond that the first page is no longer a summary.
const MY_PAGES: usize = 3;
/// Of comments, reviews, conversations and checks, with 100 each.
const PAGES: usize = 10;
/// Of a log. Only its end is shown.
const MAX_LOG: usize = 32 * 1024 * 1024;

mod work;

pub struct Github {
    http: Http,
    /// Address of the site, for the pages.
    site: Url,
    /// Where each API is, below `http`.
    rest: &'static str,
    graphql: &'static str,
    me: OnceCell<String>,
}

/// The answer of GraphQL. A token may not see part of what was asked: the rest still comes.
struct Data {
    value: Value,
    /// Something was refused, and is `null` in `value`.
    partial: bool,
}

impl Github {
    pub fn new(config: AccountConfig) -> Result<Self> {
        let token = config
            .token
            .ok_or_else(|| Error::new(ErrorCode::AuthFailed, "the account has no token"))?;
        let site =
            Url::parse(config.account.url.trim()).map_err(|_| Error::invalid("invalid address"))?;
        let public = matches!(
            site.host_str(),
            Some("github.com" | "www.github.com" | "api.github.com")
        );
        let (base, rest, graphql) = if public {
            ("https://api.github.com".to_owned(), "", "graphql")
        } else {
            (config.account.url, "api/v3/", "api/graphql")
        };
        let mut options = HttpOptions::new(base, Auth::Bearer(token));
        options.channels = config.channels;
        options.ca_cert_path = config.account.ca_cert_path;
        options.allow_plain_http = config.account.allow_plain_http;
        Ok(Self {
            http: Http::new(options)?.with_header("x-github-api-version", "2022-11-28")?,
            site: if public {
                Url::parse("https://github.com").map_err(|_| Error::invalid("invalid address"))?
            } else {
                site
            },
            rest,
            graphql,
            me: OnceCell::new(),
        })
    }

    fn repo(&self, project: &str) -> Result<String> {
        let (owner, name) = names(project)?;
        Ok(format!(
            "{}repos/{}/{}",
            self.rest,
            segment(owner),
            segment(name)
        ))
    }

    async fn ask(&self, query: &str, variables: Value) -> Result<Data> {
        let body = json!({ "query": query, "variables": variables });
        let mut answer = self.http.post(self.graphql, &body).await?;
        let value = answer["data"].take();
        let error = &answer["errors"][0];
        // A refusal deep in the answer leaves the rest usable.
        let useful = value
            .as_object()
            .is_some_and(|o| o.values().any(|v| !v.is_null()));
        if !error.is_null() && !useful {
            return Err(self.failure(error));
        }
        Ok(Data {
            value,
            partial: !error.is_null(),
        })
    }

    /// A mutation is only done if nothing at all was refused.
    async fn mutate(&self, name: &str, input: Value) -> Result<()> {
        let mut kind = name.to_owned();
        if let Some(first) = kind.get_mut(..1) {
            first.make_ascii_uppercase();
        }
        let query = format!(
            "mutation($input: {kind}Input!) {{ {name}(input: $input) {{ clientMutationId }} }}"
        );
        let body = json!({ "query": query, "variables": { "input": input } });
        let answer = self.http.post(self.graphql, &body).await?;
        match &answer["errors"][0] {
            Value::Null => Ok(()),
            error => Err(self.failure(error)),
        }
    }

    fn failure(&self, error: &Value) -> Error {
        let message = self.http.redact(&text(error, "message"));
        let code = match error["type"].as_str() {
            Some("NOT_FOUND") => ErrorCode::NotFound,
            Some("FORBIDDEN" | "INSUFFICIENT_SCOPES") => ErrorCode::PermissionDenied,
            Some("RATE_LIMITED") => ErrorCode::RateLimited,
            // The commit sent with a merge is no longer the last one.
            _ if message.contains("Head branch was modified") => ErrorCode::Conflict,
            _ => ErrorCode::InvalidInput,
        };
        Error::new(code, message)
    }

    async fn me(&self) -> Result<&str> {
        self.me
            .get_or_try_init(|| async {
                let data = self.ask("query { viewer { login } }", json!({})).await?;
                Ok(text(&data.value["viewer"], "login"))
            })
            .await
            .map(String::as_str)
    }

    async fn search(
        &self,
        words: &str,
        cursor: Option<&str>,
    ) -> Result<(Vec<PullSummary>, Option<String>)> {
        let query = format!(
            "query($words: String!, $after: String) {{ \
             search(type: ISSUE, query: $words, first: {PAGE}, after: $after) {{ \
             pageInfo {{ hasNextPage endCursor }} nodes {{ ... on PullRequest {{ {SUMMARY} }} }} }} }}"
        );
        let variables = json!({ "words": words, "after": cursor });
        let data = self.ask(&query, variables).await?;
        let me = self.me().await?;
        let found = &data.value["search"];
        let pulls = list(found, "nodes")
            // What the token may not see comes as `null`.
            .filter(|v| v["number"].is_u64())
            .map(|v| summary(v, me))
            .collect();
        Ok((pulls, next_page(found)))
    }

    async fn collect(&self, words: &str) -> Result<Vec<PullSummary>> {
        let words = format!("is:pr is:open archived:false {words} sort:updated-desc");
        let mut out = Vec::new();
        let mut cursor = None;
        for _ in 0..MY_PAGES {
            let (found, next) = self.search(&words, cursor.as_deref()).await?;
            out.extend(found);
            cursor = next;
            if cursor.is_none() {
                break;
            }
        }
        Ok(out)
    }

    /// Fields of a pull. `NotFound` when the token cannot see it.
    async fn read(&self, pull: &PullRef, fields: &str) -> Result<Data> {
        let (owner, name) = names(&pull.project)?;
        let query = format!(
            "query($owner: String!, $name: String!, $number: Int!) {{ \
             repository(owner: $owner, name: $name) {{ pullRequest(number: $number) {{ {fields} }} }} }}"
        );
        let variables = json!({ "owner": owner, "name": name, "number": pull.number });
        let mut data = self.ask(&query, variables).await?;
        data.value = data.value["repository"]["pullRequest"].take();
        if data.value.is_null() {
            return Err(Error::not_found(&pull.project));
        }
        Ok(data)
    }

    /// Every item of a list of the pull, such as its comments.
    async fn all(&self, pull: &PullRef, field: &str, fields: &str) -> Result<Vec<Value>> {
        self.all_of(&pull.project, "pullRequest", pull.number, field, fields)
            .await
    }

    /// `holder` is `pullRequest` or `issue`.
    async fn all_of(
        &self,
        project: &str,
        holder: &str,
        number: u64,
        field: &str,
        fields: &str,
    ) -> Result<Vec<Value>> {
        let (owner, name) = names(project)?;
        let query = format!(
            "query($owner: String!, $name: String!, $number: Int!, $after: String) {{ \
             repository(owner: $owner, name: $name) {{ item: {holder}(number: $number) {{ \
             items: {field}(first: 100, after: $after) {{ pageInfo {{ hasNextPage endCursor }} \
             nodes {{ {fields} }} }} }} }} }}"
        );
        let mut out = Vec::new();
        let mut cursor: Option<String> = None;
        for _ in 0..PAGES {
            let variables =
                json!({ "owner": owner, "name": name, "number": number, "after": cursor });
            let mut data = self.ask(&query, variables).await?.value;
            let found = &mut data["repository"]["item"]["items"];
            cursor = next_page(found);
            if let Value::Array(nodes) = found["nodes"].take() {
                out.extend(nodes.into_iter().filter(|n| !n.is_null()));
            }
            if cursor.is_none() {
                break;
            }
        }
        Ok(out)
    }

    async fn checks(&self, pipeline: &PipelineRef) -> Result<(Vec<Value>, bool)> {
        let (owner, name) = names(&pipeline.project)?;
        let mut out = Vec::new();
        let mut cursor: Option<String> = None;
        for _ in 0..PAGES {
            let variables =
                json!({ "owner": owner, "name": name, "sha": pipeline.id, "after": cursor });
            let mut data = self.ask(CHECKS, variables).await?;
            if data.partial {
                return Ok((Vec::new(), true));
            }
            let found = &mut data.value["repository"]["object"]["statusCheckRollup"]["contexts"];
            cursor = next_page(found);
            if let Value::Array(nodes) = found["nodes"].take() {
                out.extend(nodes);
            }
            if cursor.is_none() {
                break;
            }
        }
        Ok((out, false))
    }

    /// For a fine-grained token, which cannot read the checks: only what GitHub Actions ran.
    async fn actions(&self, pipeline: &PipelineRef) -> Result<Vec<PipelineStage>> {
        let repo = self.repo(&pipeline.project)?;
        let query = [("head_sha", pipeline.id.as_str()), ("per_page", "30")];
        let runs = self
            .http
            .get(&format!("{repo}/actions/runs"), &query)
            .await?;
        let mut stages = Vec::new();
        for run in list(&runs, "workflow_runs") {
            let path = format!("{repo}/actions/runs/{}/jobs", segment(&id(&run["id"])));
            let jobs = self.http.get(&path, &[("per_page", "100")]).await?;
            let jobs = list(&jobs, "jobs")
                .map(|v| PipelineJob {
                    id: id(&v["id"]),
                    name: text(v, "name"),
                    state: check_state(v),
                    url: text(v, "html_url"),
                    started_at: time(v, "started_at"),
                    duration_secs: seconds(v, "started_at", "completed_at"),
                    ..PipelineJob::default()
                })
                .collect();
            stages.push(stage(text(run, "name"), jobs));
        }
        Ok(stages)
    }

    async fn unread(&self) -> Result<Vec<ForgeMention>> {
        let path = format!("{}notifications", self.rest);
        let query = [("participating", "true"), ("per_page", "50")];
        let answer = self.http.get(&path, &query).await?;
        Ok(answer
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|v| {
                let subject = &v["subject"];
                let (target, page) = match subject["type"].as_str()? {
                    "PullRequest" => (MentionTarget::Pull, "pull"),
                    "Issue" => (MentionTarget::Issue, "issues"),
                    _ => return None,
                };
                let wanted = match v["reason"].as_str()? {
                    "mention" | "team_mention" => true,
                    "assign" => target == MentionTarget::Issue,
                    _ => false,
                };
                let project = text(&v["repository"], "full_name");
                let number: u64 = subject["url"].as_str()?.rsplit('/').next()?.parse().ok()?;
                wanted.then(|| ForgeMention {
                    id: id(&v["id"]),
                    target,
                    number: Some(number),
                    title: text(subject, "title"),
                    url: self.page(&format!("{project}/{page}/{number}")),
                    project,
                    author: ForgeUser::default(),
                    created_at: time(v, "updated_at").unwrap_or_default(),
                })
            })
            .collect())
    }

    /// Open issues assigned to the user, for a token that cannot read the notifications.
    async fn assigned(&self) -> Result<Vec<ForgeMention>> {
        let query = "query($words: String!) { search(type: ISSUE, query: $words, first: 50) { nodes { \
             ... on Issue { id number title url createdAt repository { nameWithOwner } author { login } } } } }";
        let words = "is:issue is:open archived:false assignee:@me sort:updated-desc";
        let data = self.ask(query, json!({ "words": words })).await?;
        Ok(list(&data.value["search"], "nodes")
            .filter(|v| v["number"].is_u64())
            .map(|v| ForgeMention {
                id: text(v, "id"),
                target: MentionTarget::Issue,
                project: text(&v["repository"], "nameWithOwner"),
                number: v["number"].as_u64(),
                title: text(v, "title"),
                url: text(v, "url"),
                author: user(&v["author"]),
                created_at: time(v, "createdAt").unwrap_or_default(),
            })
            .collect())
    }

    fn page(&self, path: &str) -> String {
        format!("{}/{path}", self.site.as_str().trim_end_matches('/'))
    }

    /// Records a review of the commit on the screen. GitHub accepts it on an old commit, so the last
    /// one is checked before.
    async fn review(
        &self,
        pull: &PullRef,
        event: &str,
        sha: Option<&str>,
        body: &str,
    ) -> Result<()> {
        let found = self.read(pull, "id headRefOid").await?.value;
        let head = text(&found, "headRefOid");
        if sha.is_some_and(|sha| sha != head) {
            return Err(Error::new(ErrorCode::Conflict, "there are new commits"));
        }
        let mut input = json!({ "pullRequestId": found["id"], "event": event, "commitOID": head });
        if !body.is_empty() {
            input["body"] = body.into();
        }
        self.mutate("addPullRequestReview", input).await
    }

    async fn merge(
        &self,
        pull: &PullRef,
        head_sha: &str,
        squash: bool,
        remove_branch: bool,
        when_ready: bool,
    ) -> Result<()> {
        if head_sha.is_empty() {
            return Err(Error::invalid("the commit on the screen is not known"));
        }
        let fields = "id headRefName isCrossRepository repository { viewerDefaultMergeMethod \
             mergeCommitAllowed rebaseMergeAllowed deleteBranchOnMerge }";
        let found = self.read(pull, fields).await?.value;
        let repository = &found["repository"];
        let input = json!({
            "pullRequestId": found["id"],
            "expectedHeadOid": head_sha,
            "mergeMethod": merge_method(repository, squash),
        });
        if when_ready {
            return self.mutate("enablePullRequestAutoMerge", input).await;
        }
        self.mutate("mergePullRequest", input).await?;
        let kept = remove_branch
            && !flag(&found, "isCrossRepository")
            && !flag(repository, "deleteBranchOnMerge");
        if kept {
            let branch: Vec<_> = found["headRefName"]
                .as_str()
                .unwrap_or_default()
                .split('/')
                .map(segment)
                .collect();
            let path = format!(
                "{}/git/refs/heads/{}",
                self.repo(&pull.project)?,
                branch.join("/")
            );
            // Not a failure of the merge, which is done.
            self.http.delete(&path).await.map_err(|e| {
                let message = format!("merged, but the branch was not deleted: {}", e.message);
                Error::new(ErrorCode::Unsupported, message)
            })?;
        }
        Ok(())
    }
}

/// Of a pull, for the lists. The checks go through the commit, as older servers only have them there.
const SUMMARY: &str = "number title url state isDraft createdAt updatedAt headRefName baseRefName \
    headRefOid mergeable mergeStateStatus reviewDecision viewerDidAuthor \
    comments { totalCount } repository { nameWithOwner } author { login ... on User { name } } \
    labels(first: 10) { nodes { name color } } \
    commits(last: 1) { nodes { commit { statusCheckRollup { state } } } } \
    reviewRequests(first: 20) { nodes { requestedReviewer { ... on User { login name } ... on Team { slug } } } } \
    latestReviews(first: 20) { nodes { state author { login ... on User { name } } } } \
    latestOpinionatedReviews(first: 20) { nodes { id state author { login ... on User { name } } commit { oid } } } \
    viewerLatestReview { state commit { oid } } \
    reviewThreads(first: 50) { nodes { isResolved comments(last: 1) { nodes { author { login } } } } }";

const DETAIL: &str = "body changedFiles assignees(first: 10) { nodes { login name } } \
    autoMergeRequest { enabledAt } baseRef { refUpdateRule { requiredApprovingReviewCount } }";

const COMMENT: &str = "id body createdAt lastEditedAt author { login ... on User { name } }";

const CHECKS: &str = "query($owner: String!, $name: String!, $sha: GitObjectID!, $after: String) { \
    repository(owner: $owner, name: $name) { object(oid: $sha) { ... on Commit { statusCheckRollup { \
    contexts(first: 100, after: $after) { pageInfo { hasNextPage endCursor } nodes { __typename \
    ... on CheckRun { databaseId name status conclusion startedAt completedAt url \
    checkSuite { app { name } workflowRun { workflow { name } } } } \
    ... on StatusContext { context state targetUrl createdAt } } } } } } } }";

fn names(project: &str) -> Result<(&str, &str)> {
    project
        .split_once('/')
        .filter(|(owner, name)| !owner.is_empty() && !name.is_empty() && !name.contains('/'))
        .ok_or_else(|| Error::invalid("the project must be owner/name"))
}

fn next_page(connection: &Value) -> Option<String> {
    let page = &connection["pageInfo"];
    flag(page, "hasNextPage")
        .then(|| some_text(page, "endCursor"))
        .flatten()
}

/// Pictures live in another server, which would learn who uses it.
fn user(v: &Value) -> ForgeUser {
    ForgeUser {
        username: some_text(v, "login").unwrap_or_else(|| text(v, "slug")),
        name: text(v, "name"),
        avatar_url: None,
    }
}

fn review_state(v: &Value) -> ReviewState {
    match v["state"].as_str() {
        Some("APPROVED") => ReviewState::Approved,
        Some("CHANGES_REQUESTED") => ReviewState::ChangesRequested,
        Some("COMMENTED") => ReviewState::Commented,
        // Dismissed, or not sent yet.
        _ => ReviewState::Pending,
    }
}

fn is_opinion(review: &Value) -> bool {
    matches!(
        review_state(review),
        ReviewState::Approved | ReviewState::ChangesRequested
    )
}

/// The approval or the request for changes that is valid now.
fn opinion_of<'a>(v: &'a Value, me: &str) -> Option<&'a Value> {
    list(&v["latestOpinionatedReviews"], "nodes")
        .find(|r| r["author"]["login"] == me && is_opinion(r))
}

fn summary(v: &Value, me: &str) -> PullSummary {
    // Asked again after a review: the request is what counts.
    let mut reviewers: Vec<Reviewer> = list(&v["reviewRequests"], "nodes")
        .map(|r| &r["requestedReviewer"])
        .filter(|r| r.is_object())
        .map(|r| Reviewer {
            user: user(r),
            state: ReviewState::Pending,
        })
        .collect();
    let author = user(&v["author"]);
    // An answer in the code is also a review, and must not hide an approval given before it. One
    // that was dismissed is the last opinion of that person, and counts as none.
    let opinions = list(&v["latestOpinionatedReviews"], "nodes").filter(|r| is_opinion(r));
    for review in opinions.chain(list(&v["latestReviews"], "nodes")) {
        let who = user(&review["author"]);
        // Answers of the author to the reviews also count as a review there.
        if who.username != author.username
            && !reviewers.iter().any(|r| r.user.username == who.username)
        {
            reviewers.push(Reviewer {
                user: who,
                state: review_state(review),
            });
        }
    }
    let mine = opinion_of(v, me).unwrap_or(&v["viewerLatestReview"]);
    let requested = reviewers
        .iter()
        .any(|r| r.user.username == me && r.state == ReviewState::Pending);
    let my_review = if flag(v, "viewerDidAuthor") {
        None
    } else if requested {
        Some(ReviewState::Pending)
    } else {
        mine.is_object().then(|| review_state(mine))
    };
    let threads: Vec<&Value> = list(&v["reviewThreads"], "nodes")
        .filter(|t| !flag(t, "isResolved"))
        .collect();
    let head_sha = text(v, "headRefOid");
    PullSummary {
        reference: PullRef {
            project: text(&v["repository"], "nameWithOwner"),
            number: v["number"].as_u64().unwrap_or_default(),
        },
        title: text(v, "title"),
        url: text(v, "url"),
        state: match v["state"].as_str() {
            Some("MERGED") => PullState::Merged,
            Some("CLOSED") => PullState::Closed,
            _ => PullState::Open,
        },
        draft: flag(v, "isDraft"),
        author,
        created_at: time(v, "createdAt").unwrap_or_default(),
        updated_at: time(v, "updatedAt").unwrap_or_default(),
        source_branch: text(v, "headRefName"),
        target_branch: text(v, "baseRefName"),
        labels: list(&v["labels"], "nodes")
            .map(|l| ForgeLabel {
                name: text(l, "name"),
                color: some_text(l, "color").map(|c| format!("#{c}")),
            })
            .collect(),
        pipeline: v["commits"]["nodes"][0]["commit"]["statusCheckRollup"]["state"]
            .as_str()
            .map(status_state),
        conflicts: v["mergeable"] == "CONFLICTING",
        // Without a rule there is no decision, and one approval is what there is to wait for.
        approved: match v["reviewDecision"].as_str() {
            Some(decision) => decision == "APPROVED",
            None => reviewers.iter().any(|r| r.state == ReviewState::Approved),
        },
        mergeable: matches!(
            v["mergeStateStatus"].as_str(),
            Some("CLEAN" | "HAS_HOOKS" | "UNSTABLE")
        ),
        comments: count(&v["comments"], "totalCount"),
        open_threads: threads.len().try_into().unwrap_or(u32::MAX),
        outdated_review: my_review.is_some_and(|r| r != ReviewState::Pending)
            && some_text(&mine["commit"], "oid").is_some_and(|oid| oid != head_sha),
        waiting_reply: threads.iter().any(|t| {
            some_text(&t["comments"]["nodes"][0]["author"], "login").is_some_and(|a| a != me)
        }),
        my_review,
        reviewers,
        head_sha,
    }
}

fn status_state(state: &str) -> RunState {
    match state {
        "SUCCESS" => RunState::Success,
        "FAILURE" | "ERROR" => RunState::Failed,
        _ => RunState::Pending,
    }
}

/// GraphQL answers in capitals and REST in lower case.
pub(super) fn check_state(v: &Value) -> RunState {
    let lower = |key: &str| v[key].as_str().unwrap_or_default().to_ascii_lowercase();
    match (lower("status").as_str(), lower("conclusion").as_str()) {
        ("completed", "success" | "neutral") => RunState::Success,
        ("completed", "skipped" | "stale") => RunState::Skipped,
        ("completed", "cancelled") => RunState::Canceled,
        ("completed", "action_required") => RunState::Manual,
        ("completed", _) => RunState::Failed,
        ("in_progress", _) => RunState::Running,
        _ => RunState::Pending,
    }
}

pub(super) fn seconds(v: &Value, from: &str, to: &str) -> Option<f64> {
    let millis = time(v, to)? - time(v, from)?;
    #[allow(clippy::cast_precision_loss)]
    (millis >= 0).then_some(millis as f64 / 1000.0)
}

pub(super) fn stage(name: String, jobs: Vec<PipelineJob>) -> PipelineStage {
    PipelineStage {
        name,
        state: crate::service::stage_state(&jobs),
        jobs,
    }
}

/// One stage for each workflow, or for each app that is not GitHub Actions.
fn stages(checks: &[Value]) -> Vec<PipelineStage> {
    let mut out: Vec<(String, Vec<PipelineJob>)> = Vec::new();
    for v in checks {
        let (group, job) = if v["__typename"] == "StatusContext" {
            let name = text(v, "context");
            let job = PipelineJob {
                // Not of GitHub Actions: there is no log to ask for.
                id: format!("status:{name}"),
                name,
                state: v["state"].as_str().map(status_state).unwrap_or_default(),
                url: text(v, "targetUrl"),
                started_at: time(v, "createdAt"),
                ..PipelineJob::default()
            };
            ("Status".to_owned(), job)
        } else {
            let suite = &v["checkSuite"];
            let workflow = some_text(&suite["workflowRun"]["workflow"], "name");
            let number = id(&v["databaseId"]);
            let job = PipelineJob {
                id: if workflow.is_some() {
                    number
                } else {
                    format!("check:{number}")
                },
                name: text(v, "name"),
                state: check_state(v),
                url: text(v, "url"),
                started_at: time(v, "startedAt"),
                duration_secs: seconds(v, "startedAt", "completedAt"),
                ..PipelineJob::default()
            };
            (workflow.unwrap_or_else(|| text(&suite["app"], "name")), job)
        };
        match out.iter_mut().find(|(name, _)| *name == group) {
            Some((_, jobs)) => jobs.push(job),
            None => out.push((group, vec![job])),
        }
    }
    out.into_iter()
        .map(|(name, jobs)| stage(name, jobs))
        .collect()
}

fn blockers(v: &Value, pull: &PullSummary) -> Vec<MergeBlocker> {
    if pull.state != PullState::Open {
        return vec![MergeBlocker::NotOpen];
    }
    let mut out = Vec::new();
    if pull.draft {
        out.push(MergeBlocker::Draft);
    }
    if pull.conflicts {
        out.push(MergeBlocker::Conflicts);
    }
    match v["mergeStateStatus"].as_str() {
        Some("BEHIND") => out.push(MergeBlocker::NeedsRebase),
        Some("UNKNOWN") => out.push(MergeBlocker::Checking),
        // It does not say why: these are the likely reasons.
        Some("BLOCKED") => {
            match v["reviewDecision"].as_str() {
                Some("REVIEW_REQUIRED") => out.push(MergeBlocker::Approvals),
                Some("CHANGES_REQUESTED") => out.push(MergeBlocker::ChangesRequested),
                _ => {}
            }
            match pull.pipeline {
                Some(RunState::Pending | RunState::Running) => {
                    out.push(MergeBlocker::PipelineRunning);
                }
                Some(RunState::Failed) => out.push(MergeBlocker::PipelineFailed),
                _ => {}
            }
            if out.is_empty() && pull.open_threads > 0 {
                out.push(MergeBlocker::OpenThreads);
            }
            if out.is_empty() {
                out.push(MergeBlocker::Other);
            }
        }
        _ => {}
    }
    out
}

fn squash_rule(repository: &Value) -> SquashRule {
    let other = flag(repository, "mergeCommitAllowed") || flag(repository, "rebaseMergeAllowed");
    match (flag(repository, "squashMergeAllowed"), other) {
        (true, false) => SquashRule::Always,
        (false, _) => SquashRule::Never,
        (true, true) => SquashRule::Optional,
    }
}

/// Without squash, the one the repository prefers among the others.
fn merge_method(repository: &Value, squash: bool) -> &'static str {
    if squash {
        return "SQUASH";
    }
    let merge = flag(repository, "mergeCommitAllowed");
    let rebase = flag(repository, "rebaseMergeAllowed");
    if rebase && (!merge || repository["viewerDefaultMergeMethod"] == "REBASE") {
        return "REBASE";
    }
    "MERGE"
}

fn file(v: &Value) -> PullFile {
    let path = text(v, "filename");
    let change = match v["status"].as_str() {
        Some("added" | "copied") => FileChange::Added,
        Some("removed") => FileChange::Removed,
        Some("renamed") => FileChange::Renamed,
        _ => FileChange::Modified,
    };
    PullFile {
        old_path: some_text(v, "previous_filename").unwrap_or_else(|| path.clone()),
        path,
        additions: count(v, "additions"),
        deletions: count(v, "deletions"),
        // Nothing to show in a file that only changed its name.
        patch: some_text(v, "patch").or_else(|| {
            (change == FileChange::Renamed && count(v, "changes") == 0).then(String::new)
        }),
        change,
    }
}

fn comment(v: &Value) -> PullComment {
    PullComment {
        id: text(v, "id"),
        author: user(&v["author"]),
        body: text(v, "body"),
        created_at: time(v, "createdAt").unwrap_or_default(),
        edited: !v["lastEditedAt"].is_null(),
        system: false,
    }
}

/// A comment that nobody can answer in place.
fn single(v: &Value) -> PullThread {
    PullThread {
        id: text(v, "id"),
        comments: vec![comment(v)],
        ..PullThread::default()
    }
}

fn thread(v: &Value) -> PullThread {
    let line = |key: &str| v[key].as_u64().and_then(|n| n.try_into().ok());
    // The first is missing when the line is no longer in the changes.
    let at = line("line").or_else(|| line("originalLine"));
    let old = v["diffSide"] == "LEFT";
    PullThread {
        id: text(v, "id"),
        resolvable: true,
        resolved: flag(v, "isResolved"),
        can_reply: true,
        place: Some(ThreadPlace {
            path: text(v, "path"),
            old_line: at.filter(|_| old),
            new_line: at.filter(|_| !old),
        }),
        comments: list(&v["comments"], "nodes").map(comment).collect(),
    }
}

#[async_trait]
impl Forge for Github {
    async fn test(&self) -> Result<ForgeTest> {
        let answer = self
            .http
            .get_answer(&format!("{}user", self.rest), &[])
            .await?;
        let v = answer.json()?;
        if v["login"].as_str().is_none() {
            return Err(Error::new(
                ErrorCode::Unsupported,
                "unexpected answer from the server",
            ));
        }
        // Only a classic token tells its scopes.
        let scopes: Vec<String> = answer
            .header("x-oauth-scopes")
            .unwrap_or_default()
            .split(',')
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
            .collect();
        let has = |any: &[&str]| scopes.iter().any(|s| any.contains(&s.as_str()));
        let mut missing_scopes = Vec::new();
        if answer.header("x-oauth-scopes").is_some() {
            if !has(&["repo"]) {
                missing_scopes.push("repo".to_owned());
            }
            if !has(&["read:org", "write:org", "admin:org"]) {
                missing_scopes.push("read:org".to_owned());
            }
        }
        Ok(ForgeTest {
            user: user(&v),
            version: answer
                .header("x-github-enterprise-version")
                .map(ToOwned::to_owned),
            // "2027-01-31 12:00:00 UTC"
            token_expires_on: answer
                .header("github-authentication-token-expiration")
                .and_then(|d| d.get(..10))
                .map(ToOwned::to_owned),
            scopes,
            missing_scopes,
        })
    }

    async fn username(&self) -> Result<String> {
        self.me().await.map(ToOwned::to_owned)
    }

    async fn pulls(&self, filter: &PullFilter) -> Result<PullPage> {
        let project = filter
            .project
            .as_deref()
            .map(str::trim)
            .filter(|p| !p.is_empty());
        let mut words = vec!["is:pr".to_owned()];
        words.push(
            match filter.state {
                PullState::Open => "is:open",
                PullState::Closed => "is:closed is:unmerged",
                PullState::Merged => "is:merged",
            }
            .to_owned(),
        );
        if let Some(project) = project {
            let (owner, name) = names(project)?;
            words.push(format!("repo:\"{}/{}\"", plain(owner), plain(name)));
        }
        match filter.role {
            PullRole::Author => words.push("author:@me".into()),
            PullRole::Reviewer => words.push("review-requested:@me".into()),
            PullRole::Assignee => words.push("assignee:@me".into()),
            // Without a project it would be everything that is public.
            PullRole::Any if project.is_none() => words.push("involves:@me".into()),
            PullRole::Any => {}
        }
        let typed = plain(filter.text.trim());
        if !typed.is_empty() {
            words.push(format!("in:title \"{typed}\""));
        }
        words.push("sort:updated-desc".into());
        let (items, next) = self
            .search(&words.join(" "), filter.cursor.as_deref())
            .await?;
        Ok(PullPage { items, next })
    }

    async fn my_pulls(&self, role: PullRole) -> Result<Vec<PullSummary>> {
        // A review takes the pull out of the requests; new commits after it still matter.
        let (first, second) = if role == PullRole::Reviewer {
            ("review-requested:@me", "reviewed-by:@me -author:@me")
        } else {
            ("author:@me", "assignee:@me -author:@me")
        };
        let (mut out, more) = futures::try_join!(self.collect(first), self.collect(second))?;
        if role == PullRole::Reviewer {
            for pull in &mut out {
                // Asked of a team of the user: there is no request with their name.
                pull.my_review = Some(ReviewState::Pending);
            }
        }
        for pull in more {
            if !out.iter().any(|p| p.reference == pull.reference) {
                out.push(pull);
            }
        }
        Ok(out)
    }

    async fn mentions(&self) -> Result<Vec<ForgeMention>> {
        match self.unread().await {
            // Only classic tokens can read the notifications.
            Err(e) if matches!(e.code, ErrorCode::PermissionDenied | ErrorCode::NotFound) => {
                self.assigned().await
            }
            r => r,
        }
    }

    async fn pull(&self, pull: &PullRef) -> Result<PullDetail> {
        let fields = format!(
            "{SUMMARY} {DETAIL} repository {{ viewerPermission isArchived viewerDefaultMergeMethod \
             deleteBranchOnMerge squashMergeAllowed mergeCommitAllowed rebaseMergeAllowed }}"
        );
        let data = self.read(pull, &fields).await?;
        let v = &data.value;
        let summary = summary(v, self.me().await?);
        let repository = &v["repository"];
        let approved_by: Vec<ForgeUser> = summary
            .reviewers
            .iter()
            .filter(|r| r.state == ReviewState::Approved)
            .map(|r| r.user.clone())
            .collect();
        let given: u32 = approved_by.len().try_into().unwrap_or(u32::MAX);
        let missing = v["reviewDecision"] == "REVIEW_REQUIRED";
        let rule = count(
            &v["baseRef"]["refUpdateRule"],
            "requiredApprovingReviewCount",
        );
        let approvals_required = rule.max(missing.into());
        Ok(PullDetail {
            body: text(v, "body"),
            assignees: list(&v["assignees"], "nodes").map(user).collect(),
            // The ones given may not count, as those of who cannot write.
            approvals_left: if missing {
                approvals_required.saturating_sub(given).max(1)
            } else {
                0
            },
            approvals_required,
            i_approved: summary.my_review == Some(ReviewState::Approved),
            can_approve: !flag(v, "viewerDidAuthor") && !flag(repository, "isArchived"),
            can_merge: !flag(repository, "isArchived")
                && matches!(
                    repository["viewerPermission"].as_str(),
                    Some("ADMIN" | "MAINTAIN" | "WRITE")
                ),
            password_to_approve: false,
            blockers: blockers(v, &summary),
            // Without permission to see the checks there may still be something in Actions.
            pipeline: (summary.pipeline.is_some() || data.partial).then(|| PipelineRef {
                project: summary.reference.project.clone(),
                id: summary.head_sha.clone(),
            }),
            squash: repository["viewerDefaultMergeMethod"] == "SQUASH",
            squash_rule: squash_rule(repository),
            remove_branch: flag(repository, "deleteBranchOnMerge"),
            auto_merge: v["autoMergeRequest"].is_object(),
            changed_files: Some(count(v, "changedFiles")),
            approved_by,
            summary,
        })
    }

    async fn threads(&self, pull: &PullRef) -> Result<Vec<PullThread>> {
        let conversation = format!(
            "id isResolved path line originalLine diffSide comments(first: 100) {{ nodes {{ {COMMENT} }} }}"
        );
        let (comments, reviews, threads) = futures::try_join!(
            self.all(pull, "comments", COMMENT),
            self.all(pull, "reviews", COMMENT),
            self.all(pull, "reviewThreads", &conversation),
        )?;
        let mut out: Vec<PullThread> = comments.iter().map(single).collect();
        // Most reviews have only comments in the code, which are the conversations.
        out.extend(
            reviews
                .iter()
                .filter(|v| some_text(v, "body").is_some())
                .map(single),
        );
        out.extend(threads.iter().map(thread));
        out.sort_by_key(|t| t.comments.first().map(|c| c.created_at));
        Ok(out)
    }

    async fn diff(&self, pull: &PullRef) -> Result<PullDiff> {
        let found = self.read(pull, "headRefOid baseRefOid").await?.value;
        let path = format!("{}/pulls/{}/files", self.repo(&pull.project)?, pull.number);
        let query = [("per_page", "100")];
        let pages = self.http.get_pages(&path, &query, PAGES).await?;
        let base = text(&found, "baseRefOid");
        Ok(PullDiff {
            files: pages.items.iter().map(file).collect(),
            start_sha: base.clone(),
            base_sha: base,
            head_sha: text(&found, "headRefOid"),
            truncated: pages.more,
        })
    }

    async fn pipeline(&self, pipeline: &PipelineRef) -> Result<Pipeline> {
        let (checks, refused) = self.checks(pipeline).await?;
        let stages = if refused {
            self.actions(pipeline).await?
        } else {
            stages(&checks)
        };
        let jobs: Vec<PipelineJob> = stages.iter().flat_map(|s| s.jobs.clone()).collect();
        Ok(Pipeline {
            reference: pipeline.clone(),
            state: crate::service::stage_state(&jobs),
            sha: pipeline.id.clone(),
            url: self.page(&format!(
                "{}/commit/{}/checks",
                pipeline.project, pipeline.id
            )),
            created_at: jobs
                .iter()
                .filter_map(|j| j.started_at)
                .min()
                .unwrap_or_default(),
            stages,
            ..Pipeline::default()
        })
    }

    async fn job_log(&self, project: &str, job: &str) -> Result<JobLog> {
        // Of another service, which keeps its own log.
        if !job.bytes().all(|b| b.is_ascii_digit()) {
            return Ok(JobLog::default());
        }
        let path = format!("{}/actions/jobs/{job}/logs", self.repo(project)?);
        match self.http.download(&path, &[], MAX_LOG).await {
            Ok(answer) => {
                let (text, truncated) = job_log(&String::from_utf8_lossy(&answer.body));
                Ok(JobLog { text, truncated })
            }
            // It only exists after the job ends.
            Err(e) if e.code == ErrorCode::NotFound => Ok(JobLog::default()),
            Err(e) => Err(e),
        }
    }

    async fn act(
        &self,
        pull: &PullRef,
        action: &PullAction,
        _password: Option<&Secret>,
    ) -> Result<()> {
        let subject = async |name: &str| {
            let found = self.read(pull, "id").await?.value;
            self.mutate(name, json!({ "pullRequestId": found["id"] }))
                .await
        };
        match action {
            PullAction::Comment { body } => {
                let found = self.read(pull, "id").await?.value;
                self.mutate(
                    "addComment",
                    json!({ "subjectId": found["id"], "body": body }),
                )
                .await
            }
            PullAction::CommentLine {
                body,
                path,
                old_line,
                new_line,
                head_sha,
                ..
            } => {
                let found = self.read(pull, "id").await?.value;
                let (side, line) = match new_line {
                    Some(line) => ("RIGHT", Some(*line)),
                    None => ("LEFT", *old_line),
                };
                // In a review sent at once: a conversation alone would wait in a draft.
                let thread = json!({ "path": path, "line": line, "side": side, "body": body });
                let input = json!({
                    "pullRequestId": found["id"], "event": "COMMENT", "commitOID": head_sha,
                    "threads": [thread],
                });
                self.mutate("addPullRequestReview", input).await
            }
            PullAction::Reply { thread, body } => {
                let input = json!({ "pullRequestReviewThreadId": thread, "body": body });
                self.mutate("addPullRequestReviewThreadReply", input).await
            }
            PullAction::Resolve { thread, resolved } => {
                let name = if *resolved {
                    "resolveReviewThread"
                } else {
                    "unresolveReviewThread"
                };
                self.mutate(name, json!({ "threadId": thread })).await
            }
            PullAction::Approve { head_sha } => {
                self.review(pull, "APPROVE", Some(head_sha), "").await
            }
            PullAction::RequestChanges { body } => {
                self.review(pull, "REQUEST_CHANGES", None, body).await
            }
            PullAction::Unapprove => {
                let fields =
                    "latestOpinionatedReviews(first: 100) { nodes { id state author { login } } }";
                let found = self.read(pull, fields).await?.value;
                let mine = opinion_of(&found, self.me().await?)
                    .filter(|r| review_state(r) == ReviewState::Approved)
                    .ok_or_else(|| Error::new(ErrorCode::Conflict, "there is no approval"))?;
                let input = json!({
                    "pullRequestReviewId": mine["id"],
                    // Required by the service.
                    "message": "Approval withdrawn",
                });
                self.mutate("dismissPullRequestReview", input).await
            }
            PullAction::Merge {
                head_sha,
                squash,
                remove_branch,
                when_ready,
            } => {
                self.merge(pull, head_sha, *squash, *remove_branch, *when_ready)
                    .await
            }
            PullAction::CancelAutoMerge => subject("disablePullRequestAutoMerge").await,
            PullAction::SetOpen { open: true } => subject("reopenPullRequest").await,
            PullAction::SetOpen { open: false } => subject("closePullRequest").await,
            PullAction::SetDraft { draft: true } => subject("convertPullRequestToDraft").await,
            PullAction::SetDraft { draft: false } => subject("markPullRequestReadyForReview").await,
        }
    }

    async fn run_job(&self, project: &str, job: &str, action: JobAction) -> Result<()> {
        // GitHub only cancels the whole workflow, and has no job to start by hand.
        if action != JobAction::Retry || !job.bytes().all(|b| b.is_ascii_digit()) {
            return Err(Error::new(
                ErrorCode::Unsupported,
                "GitHub cannot do this to a single job",
            ));
        }
        let path = format!("{}/actions/jobs/{job}/rerun", self.repo(project)?);
        // Answers 201 with an empty object.
        self.http.post(&path, &json!({})).await.map(drop)
    }
}

/// Inside quotes in a search.
fn plain(text: &str) -> String {
    text.replace(['"', '\\'], " ")
}

#[cfg(test)]
#[path = "github_tests.rs"]
mod tests;

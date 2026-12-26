//! Gitea, and Forgejo, which keeps the same API. What older servers do not have is worked out from the
//! rest: Actions only came to the API in 1.25, and Forgejo tells the version of Gitea it follows.
use super::github::{check_state, seconds, stage};
use crate::service::{AccountConfig, Forge, stage_state};
use crate::text::{Changed, job_log, split_diff};
use crate::value::{count, flag, id, list, some_text, text, time};
use async_trait::async_trait;
use futures::{StreamExt, TryStreamExt, stream};
use hostdeck_client::{Auth, Http, HttpOptions, segment};
use hostdeck_core::forge::*;
use hostdeck_core::{Error, ErrorCode, Result, Secret};
use http::header::CONTENT_TYPE;
use http::{HeaderMap, HeaderValue, Method};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::time::Duration;
use tokio::sync::OnceCell;
use url::Url;

/// The most a server gives at once, unless it was configured otherwise.
const PAGE: usize = 50;
/// Pages of the user's own pulls: beyond that the first page is no longer a summary.
const MY_PAGES: usize = 2;
/// Of reviews, statuses and files.
const PAGES: usize = 20;
/// Pages looked through for one with something to show, when part of the filter is applied here.
const SKIPPED: usize = 5;
const PARALLEL: usize = 4;
/// Waits for the server to know whether a pull can be merged.
const CHECK: [Duration; 2] = [Duration::from_millis(300), Duration::from_millis(700)];
/// A merge waits longer, as the user is waiting for it.
const MERGE_TRIES: usize = 12;
/// Of a log. Only its end is shown.
const MAX_LOG: usize = 32 * 1024 * 1024;
const MAX_DIFF: usize = 24 * 1024 * 1024;
/// Conversations can be resolved, and jobs run again, only from this one on.
const COMPLETE: (u32, u32) = (1, 26);

mod work;

/// The user of the token.
struct Me {
    id: String,
    username: String,
    email: String,
}

pub struct Gitea {
    http: Http,
    /// Address of the site, for the pages.
    site: Url,
    me: OnceCell<Me>,
    version: OnceCell<(u32, u32)>,
}

impl Gitea {
    pub fn new(config: AccountConfig) -> Result<Self> {
        let token = config
            .token
            .ok_or_else(|| Error::new(ErrorCode::AuthFailed, "the account has no token"))?;
        let mut site =
            Url::parse(config.account.url.trim()).map_err(|_| Error::invalid("invalid address"))?;
        if !site.path().ends_with('/') {
            site.set_path(&format!("{}/", site.path()));
        }
        let mut options = HttpOptions::new(config.account.url, Auth::Bearer(token));
        options.channels = config.channels;
        options.ca_cert_path = config.account.ca_cert_path;
        options.allow_plain_http = config.account.allow_plain_http;
        Ok(Self {
            http: Http::new(options)?,
            site,
            me: OnceCell::new(),
            version: OnceCell::new(),
        })
    }

    async fn get(&self, path: &str, query: &[(&str, &str)]) -> Result<Value> {
        self.http.get(&format!("api/v1/{path}"), query).await
    }

    /// Any change. Some answer 200 or 201 without a body.
    async fn change(&self, method: Method, path: &str, body: &Value) -> Result<Value> {
        let path = format!("api/v1/{path}");
        self.http.write(method, &path, &[], Some(body)).await
    }

    /// One page, and whether there is another. The address of the next one is not followed: it has the
    /// one the server thinks it has, which may not be the one it is reached by.
    async fn page(
        &self,
        path: &str,
        query: &[(&str, &str)],
        number: usize,
    ) -> Result<(Vec<Value>, bool)> {
        let (page, limit) = (number.to_string(), PAGE.to_string());
        let mut query = query.to_vec();
        query.extend([("page", page.as_str()), ("limit", limit.as_str())]);
        let answer = self
            .http
            .get_answer(&format!("api/v1/{path}"), &query)
            .await?;
        let mut body = answer.json()?;
        if body.is_object() {
            let key = ["data", "statuses", "workflow_runs"]
                .into_iter()
                .find(|key| body.get(key).is_some())
                .ok_or_else(unexpected)?;
            body = body[key].take();
        }
        let items = match body {
            Value::Array(items) => items,
            // An empty list, in some answers.
            Value::Null => Vec::new(),
            _ => return Err(unexpected()),
        };
        let total: Option<usize> = answer
            .header("x-total-count")
            .and_then(|total| total.parse().ok());
        let more = answer.next_page().is_some()
            || match total {
                Some(total) => (number - 1) * PAGE + items.len() < total,
                None => items.len() >= PAGE,
            };
        let more = more && !items.is_empty();
        Ok((items, more))
    }

    async fn pages(
        &self,
        path: &str,
        query: &[(&str, &str)],
        most: usize,
    ) -> Result<(Vec<Value>, bool)> {
        let mut out = Vec::new();
        for number in 1..=most {
            let (items, more) = self.page(path, query, number).await?;
            out.extend(items);
            if !more {
                return Ok((out, false));
            }
        }
        Ok((out, true))
    }

    async fn me(&self) -> Result<&Me> {
        self.me
            .get_or_try_init(|| async {
                let v = self.get("user", &[]).await?;
                Ok(Me {
                    id: id(&v["id"]),
                    username: some_text(&v, "login").ok_or_else(unexpected)?,
                    email: text(&v, "email"),
                })
            })
            .await
    }

    async fn at_least(&self, wanted: (u32, u32)) -> Result<bool> {
        let found = self
            .version
            .get_or_try_init(|| async { Ok::<_, Error>(version(&self.told_version().await?)) });
        Ok(*found.await? >= wanted)
    }

    /// Empty when the token cannot ask for it, as in some older servers.
    async fn told_version(&self) -> Result<String> {
        match self.get("version", &[]).await {
            Err(e) if e.code == ErrorCode::PermissionDenied => Ok(String::new()),
            r => r.map(|v| text(&v, "version")),
        }
    }

    /// Below the site. `path` starts without a slash.
    fn address(&self, path: &str) -> String {
        format!("{}{path}", self.site)
    }

    /// Open pulls with the user in them, by the way they are.
    async fn collect(&self, relation: &str) -> Result<Vec<PullSummary>> {
        let query = [("type", "pulls"), ("state", "open"), (relation, "true")];
        let (found, _) = self.pages("repos/issues/search", &query, MY_PAGES).await?;
        Ok(found.iter().map(listed).collect())
    }

    async fn reviews(&self, place: &str) -> Result<Vec<Value>> {
        let path = format!("{place}/reviews");
        self.pages(&path, &[], PAGES).await.map(|(found, _)| found)
    }

    async fn statuses(&self, project: &str, sha: &str) -> Result<Vec<Value>> {
        let path = format!("{}/commits/{}/status", repo(project)?, segment(sha));
        self.pages(&path, &[], PAGES).await.map(|(found, _)| found)
    }

    /// Waits for the checks to be merged by itself. Before the field for it, only the history told.
    async fn is_scheduled(&self, pull: &PullRef, v: &Value) -> Result<bool> {
        if v.get("auto_merge").is_some() || v["state"] != "open" {
            return Ok(v["auto_merge"].is_object());
        }
        let path = format!("{}/issues/{}/timeline", repo(&pull.project)?, pull.number);
        let events = match self.pages(&path, &[], PAGES).await {
            // It needs a scope that reading a pull does not.
            Err(e) if matches!(e.code, ErrorCode::NotFound | ErrorCode::PermissionDenied) => {
                return Ok(false);
            }
            r => r?.0,
        };
        let last = events.iter().rev().find_map(|e| match e["type"].as_str() {
            Some("pull_scheduled_merge") => Some(true),
            Some("pull_cancel_scheduled_merge") => Some(false),
            _ => None,
        });
        Ok(last.unwrap_or(false))
    }

    /// The branch the pull goes to, with its rules. `Null` when it is gone or cannot be read.
    async fn target(&self, project: &str, branch: &str) -> Result<Value> {
        let path = format!("{}/branches/{}", repo(project)?, branch_path(branch));
        match self.get(&path, &[]).await {
            Err(e) if matches!(e.code, ErrorCode::NotFound | ErrorCode::PermissionDenied) => {
                Ok(Value::Null)
            }
            r => r,
        }
    }

    /// The pull, once the server knows whether it can be merged. Reading it may start the check, and until
    /// the end the answer is the same as with conflicts.
    async fn checked(&self, place: &str) -> Result<Value> {
        let mut v = self.get(place, &[]).await?;
        for wait in CHECK {
            if v["state"] != "open" || is_draft(&v) || flag(&v, "mergeable") {
                break;
            }
            tokio::time::sleep(wait).await;
            v = self.get(place, &[]).await?;
        }
        Ok(v)
    }

    /// Everything about a pull, except its conversations.
    async fn read(&self, pull: &PullRef) -> Result<Read> {
        let place = place(pull)?;
        let me = self.me().await?;
        let (v, reviews) = futures::try_join!(self.checked(&place), self.reviews(&place))?;
        let sha = text(&v["head"], "sha");
        let base = text(&v["base"], "ref");
        let (statuses, target) = futures::try_join!(
            self.statuses(&pull.project, &sha),
            self.target(&pull.project, &base)
        )?;
        let summary = summary(&v, &reviews, &statuses, &target, &me.username);
        Ok(Read {
            v,
            reviews,
            statuses,
            target,
            summary,
        })
    }

    /// The conversations in the changes. Each review has only the comments sent with it.
    async fn conversations(&self, place: &str, reviews: &[Value]) -> Result<Vec<PullThread>> {
        let can_resolve = self.at_least(COMPLETE).await?;
        let paths = reviews
            .iter()
            .filter(|r| r["state"] != "PENDING" && count(r, "comments_count") > 0)
            .map(|r| format!("{place}/reviews/{}/comments", id(&r["id"])));
        let found: Vec<Value> = stream::iter(paths.collect::<Vec<_>>())
            .map(|path| async move { self.get(&path, &[]).await })
            .buffered(PARALLEL)
            .try_collect()
            .await?;
        let mut comments: Vec<&Value> =
            found.iter().filter_map(Value::as_array).flatten().collect();
        comments.sort_by_key(|c| c["id"].as_u64());
        Ok(threads(&comments, can_resolve))
    }

    /// The first page needs to know what waits for the user in each pull.
    async fn enrich(&self, listed: PullSummary, talk: bool) -> Result<PullSummary> {
        let work = async {
            let read = self.read(&listed.reference).await?;
            let mut pull = read.summary;
            if talk {
                let me = &self.me().await?.username;
                let place = place(&pull.reference)?;
                let open: Vec<_> = self
                    .conversations(&place, &read.reviews)
                    .await?
                    .into_iter()
                    .filter(|t| !t.resolved)
                    .collect();
                pull.open_threads = open.len().try_into().unwrap_or(u32::MAX);
                pull.waiting_reply = open
                    .iter()
                    .filter_map(|t| t.comments.last())
                    .any(|c| c.author.username != *me);
            }
            Ok::<_, Error>(pull)
        };
        match work.await {
            // Taken from the user in between: what the list told is what there is.
            Err(e) if matches!(e.code, ErrorCode::NotFound | ErrorCode::PermissionDenied) => {
                Ok(listed)
            }
            r => r,
        }
    }

    /// Records a review of the commit on the screen. Gitea accepts it on an old commit, so the last one
    /// is checked before.
    async fn review(
        &self,
        pull: &PullRef,
        event: &str,
        sha: Option<&str>,
        body: &str,
    ) -> Result<()> {
        let place = place(pull)?;
        let found = self.get(&place, &[]).await?;
        let head = text(&found["head"], "sha");
        if sha.is_some_and(|sha| sha != head) {
            return Err(Error::new(ErrorCode::Conflict, "there are new commits"));
        }
        let body = json!({ "event": event, "body": body, "commit_id": head });
        let path = format!("{place}/reviews");
        self.change(Method::POST, &path, &body).await.map(drop)
    }

    /// One comment in the changes, sent at once.
    async fn comment_line(
        &self,
        pull: &PullRef,
        sha: Option<&str>,
        path: &str,
        line: Line,
        body: &str,
    ) -> Result<()> {
        let mut comment = json!({ "path": path, "body": body });
        match line {
            Line::New(n) => comment["new_position"] = n.into(),
            Line::Old(n) => comment["old_position"] = n.into(),
        }
        let mut review = json!({ "event": "COMMENT", "comments": [comment] });
        if let Some(sha) = sha {
            review["commit_id"] = sha.into();
        }
        let path = format!("{}/reviews", place(pull)?);
        self.change(Method::POST, &path, &review).await.map(drop)
    }

    async fn reply(&self, pull: &PullRef, thread: &str, body: &str) -> Result<()> {
        let thread = ThreadId::parse(thread)?;
        let path = format!(
            "api/v1/{}/comments/{}/replies",
            place(pull)?,
            thread.comment
        );
        let kind = HeaderValue::from_static("application/json");
        let headers = HeaderMap::from_iter([(CONTENT_TYPE, kind)]);
        let sent = serde_json::to_vec(&json!({ "body": body }))?;
        let answer = self
            .http
            .send(Method::POST, &path, &[], headers, sent)
            .await?;
        match answer.status.as_u16() {
            200..=299 => Ok(()),
            // Older servers join in a conversation the comments of the same line. The path is another
            // route there, so it may be the method that is refused.
            404 | 405 => {
                self.comment_line(pull, None, thread.path, thread.line, body)
                    .await
            }
            _ => Err(self.http.failure(&answer)),
        }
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
        let place = place(pull)?;
        let found = self.get(&place, &[]).await?;
        // The name changed, and it may be taken literally.
        let way = if self.at_least(COMPLETE).await? {
            "do"
        } else {
            "Do"
        };
        let body = json!({
            way: merge_style(&found["base"]["repo"], squash),
            "head_commit_id": head_sha,
            "delete_branch_after_merge": remove_branch,
            "merge_when_checks_succeed": when_ready,
        });
        let path = format!("{place}/merge");
        for _ in 0..MERGE_TRIES {
            match self.change(Method::POST, &path, &body).await {
                // The check may start again at any time, and until its end nothing is merged.
                Err(e) if e.message.contains("try again later") => {
                    tokio::time::sleep(CHECK[1]).await;
                    // In some servers the check only goes on when someone reads the pull.
                    self.get(&place, &[]).await?;
                }
                r => return r.map(drop),
            }
        }
        self.change(Method::POST, &path, &body).await.map(drop)
    }

    /// What Gitea Actions ran for a commit. `None` where the API does not tell.
    async fn actions(&self, project: &str, sha: &str) -> Result<Option<Vec<PipelineStage>>> {
        let repo = repo(project)?;
        let missing = |e: &Error| e.code == ErrorCode::NotFound;
        let runs = match self
            .get(&format!("{repo}/actions/runs"), &[("head_sha", sha)])
            .await
        {
            Err(e) if missing(&e) => return Ok(None),
            r => r?,
        };
        // While it cannot run again, the id takes the form of the ones that have only a page.
        let mark = if self.at_least(COMPLETE).await? {
            '-'
        } else {
            ':'
        };
        let mut stages = Vec::new();
        // The last ones come first.
        let mut runs: Vec<&Value> = list(&runs, "workflow_runs").collect();
        runs.reverse();
        for run in runs {
            let number = id(&run["id"]);
            let path = format!("{repo}/actions/runs/{}/jobs", segment(&number));
            let jobs = match self.get(&path, &[("limit", "50")]).await {
                // Forgejo has the runs, but not their jobs.
                Err(e) if missing(&e) => return Ok(None),
                r => r?,
            };
            let jobs = list(&jobs, "jobs")
                .map(|v| PipelineJob {
                    id: format!("{number}{mark}{}", id(&v["id"])),
                    name: text(v, "name"),
                    state: action_state(v),
                    url: text(v, "html_url"),
                    started_at: started(v, "started_at"),
                    duration_secs: started(v, "started_at")
                        .and_then(|_| seconds(v, "started_at", "completed_at")),
                    ..PipelineJob::default()
                })
                .collect();
            stages.push(stage(workflow(run), jobs));
        }
        Ok(Some(stages))
    }

    /// Unread notifications do not tell their reason: the search does.
    async fn addressed(&self, since: Option<&str>) -> Result<Vec<(Value, bool)>> {
        let mut mentioned = vec![("state", "all"), ("mentioned", "true")];
        let mut assigned = vec![("state", "open"), ("assigned", "true"), ("type", "issues")];
        if let Some(since) = since {
            mentioned.push(("since", since));
            assigned.push(("since", since));
        }
        let ((mentioned, _), (assigned, _)) = futures::try_join!(
            self.pages("repos/issues/search", &mentioned, MY_PAGES),
            self.pages("repos/issues/search", &assigned, MY_PAGES),
        )?;
        let mark = |items: Vec<Value>, is| items.into_iter().map(move |v| (v, is));
        Ok(mark(mentioned, false).chain(mark(assigned, true)).collect())
    }

    async fn unread(&self) -> Result<Vec<ForgeMention>> {
        let (found, _) = self.pages("notifications", &[], MY_PAGES).await?;
        let found: Vec<_> = found
            .iter()
            .filter_map(|v| {
                let subject = &v["subject"];
                let number: u64 = subject["url"].as_str()?.rsplit('/').next()?.parse().ok()?;
                matches!(subject["type"].as_str(), Some("Issue" | "Pull")).then(|| {
                    let project = text(&v["repository"], "full_name");
                    (v, (project, number))
                })
            })
            .collect();
        let Some(oldest) = found.iter().filter_map(|(v, _)| day_of(v)).min() else {
            return Ok(Vec::new());
        };
        let addressed = self.addressed(Some(&oldest.1)).await?;
        Ok(found
            .into_iter()
            .filter_map(|(v, key)| {
                let (issue, _) = addressed.iter().find(|(issue, _)| key_of(issue) == key)?;
                Some(ForgeMention {
                    id: id(&v["id"]),
                    created_at: time(v, "updated_at").unwrap_or_default(),
                    ..self.mention(issue)
                })
            })
            .collect())
    }

    fn mention(&self, issue: &Value) -> ForgeMention {
        let (project, number) = key_of(issue);
        let (target, page) = if issue["pull_request"].is_object() {
            (MentionTarget::Pull, "pulls")
        } else {
            (MentionTarget::Issue, "issues")
        };
        ForgeMention {
            id: id(&issue["id"]),
            target,
            number: Some(number),
            title: text(issue, "title"),
            url: self.address(&format!("{project}/{page}/{number}")),
            author: user(&issue["user"]),
            created_at: time(issue, "created_at").unwrap_or_default(),
            project,
        }
    }
}

struct Read {
    v: Value,
    reviews: Vec<Value>,
    statuses: Vec<Value>,
    target: Value,
    summary: PullSummary,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Line {
    Old(u32),
    New(u32),
}

/// There are no conversations in the API, only comments: the id has what is needed to answer one.
#[derive(Debug, PartialEq, Eq)]
struct ThreadId<'a> {
    comment: u64,
    line: Line,
    path: &'a str,
}

impl<'a> ThreadId<'a> {
    fn parse(text: &'a str) -> Result<Self> {
        let parse = || {
            let mut parts = text.splitn(3, ':');
            let comment = parts.next()?.parse().ok()?;
            let line = parts.next()?;
            let line = match line.strip_prefix('-') {
                Some(old) => Line::Old(old.parse().ok()?),
                None => Line::New(line.parse().ok()?),
            };
            let path = parts.next()?;
            Some(Self {
                comment,
                line,
                path,
            })
        };
        parse().ok_or_else(|| {
            Error::new(
                ErrorCode::Unsupported,
                "this conversation has no answers in place",
            )
        })
    }
}

impl std::fmt::Display for ThreadId<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (sign, line) = match self.line {
            Line::Old(line) => ("-", line),
            Line::New(line) => ("", line),
        };
        write!(f, "{}:{sign}{line}:{}", self.comment, self.path)
    }
}

fn unexpected() -> Error {
    Error::new(ErrorCode::Unsupported, "unexpected answer from the server")
}

/// `1.24.6`, or `11.0.1+gitea-1.22.0` in Forgejo.
fn version(text: &str) -> (u32, u32) {
    let text = text
        .split_once("gitea-")
        .map_or(text, |(_, followed)| followed);
    let mut parts = text
        .trim_start_matches('v')
        .split(|c: char| !c.is_ascii_digit());
    let mut next = || parts.next().and_then(|n| n.parse().ok()).unwrap_or(0);
    (next(), next())
}

fn repo(project: &str) -> Result<String> {
    project
        .split_once('/')
        .filter(|(owner, name)| !owner.is_empty() && !name.is_empty() && !name.contains('/'))
        .map(|(owner, name)| format!("repos/{}/{}", segment(owner), segment(name)))
        .ok_or_else(|| Error::invalid("the project must be owner/name"))
}

fn place(pull: &PullRef) -> Result<String> {
    Ok(format!("{}/pulls/{}", repo(&pull.project)?, pull.number))
}

fn branch_path(name: &str) -> String {
    name.split('/').map(segment).collect::<Vec<_>>().join("/")
}

/// Pictures may live in another server, which would learn who uses it.
fn user(v: &Value) -> ForgeUser {
    ForgeUser {
        username: text(v, "login"),
        name: text(v, "full_name"),
        avatar_url: None,
    }
}

fn labels(v: &Value) -> Vec<ForgeLabel> {
    list(v, "labels").map(label).collect()
}

fn label(v: &Value) -> ForgeLabel {
    ForgeLabel {
        name: text(v, "name"),
        color: some_text(v, "color").map(|c| format!("#{}", c.trim_start_matches('#'))),
    }
}

/// Project and number of an issue or pull.
fn key_of(issue: &Value) -> (String, u64) {
    (
        text(&issue["repository"], "full_name"),
        issue["number"].as_u64().unwrap_or_default(),
    )
}

/// The beginning of the day of a notification, in the time zone of the server, which the search takes.
fn day_of(v: &Value) -> Option<(i64, String)> {
    let date = v["updated_at"].as_str()?;
    let zone = date.get(19..)?;
    let start = format!("{}T00:00:00{zone}", date.get(..10)?);
    Some((time(v, "updated_at")?, start))
}

/// The name says it: servers before 1.23 have no field for it.
fn is_draft(v: &Value) -> bool {
    flag(v, "draft") || without_draft(v["title"].as_str().unwrap_or_default()).is_some()
}

fn without_draft(title: &str) -> Option<&str> {
    ["wip:", "[wip]"].iter().find_map(|mark| {
        let start = title.get(..mark.len())?;
        start
            .eq_ignore_ascii_case(mark)
            .then(|| title[mark.len()..].trim_start())
    })
}

fn state_of(v: &Value, merged: bool) -> PullState {
    if merged {
        PullState::Merged
    } else if v["state"] == "closed" {
        PullState::Closed
    } else {
        PullState::Open
    }
}

/// From a list, where a pull comes as an issue: without branches, reviews nor pipeline.
fn listed(v: &Value) -> PullSummary {
    let (project, number) = key_of(v);
    let pull = &v["pull_request"];
    PullSummary {
        reference: PullRef { project, number },
        title: text(v, "title"),
        url: text(v, "html_url"),
        state: state_of(v, flag(pull, "merged")),
        draft: flag(pull, "draft") || is_draft(v),
        author: user(&v["user"]),
        created_at: time(v, "created_at").unwrap_or_default(),
        updated_at: time(v, "updated_at").unwrap_or_default(),
        labels: labels(v),
        comments: count(v, "comments"),
        ..PullSummary::default()
    }
}

/// The last word of each person. A request after a review is what counts, and an answer in the code is
/// also a review, but does not hide an approval given before it.
fn reviewers(v: &Value, reviews: &[Value]) -> Vec<Reviewer> {
    let author = text(&v["user"], "login");
    let mut out: Vec<Reviewer> = Vec::new();
    for review in reviews {
        let (user, comment) = (reviewer(review), review["state"] == "COMMENT");
        let state = match review["state"].as_str() {
            _ if flag(review, "dismissed") => ReviewState::Commented,
            Some("APPROVED") => ReviewState::Approved,
            Some("REQUEST_CHANGES") => ReviewState::ChangesRequested,
            Some("COMMENT") => ReviewState::Commented,
            Some("REQUEST_REVIEW") => ReviewState::Pending,
            // Not sent yet.
            _ => continue,
        };
        if user.username.is_empty() || user.username == author {
            continue;
        }
        match out.iter_mut().find(|r| r.user == user) {
            Some(known) if !comment || known.state == ReviewState::Pending => known.state = state,
            Some(_) => {}
            None => out.push(Reviewer { user, state }),
        }
    }
    // Also has who already reviewed, and the author after answering.
    for asked in list(v, "requested_reviewers").map(user) {
        if asked.username != author && !out.iter().any(|r| r.user.username == asked.username) {
            out.push(Reviewer {
                user: asked,
                state: ReviewState::Pending,
            });
        }
    }
    out
}

fn reviewer(review: &Value) -> ForgeUser {
    if review["user"]["login"].is_string() {
        return user(&review["user"]);
    }
    ForgeUser {
        username: text(&review["team"], "name"),
        ..ForgeUser::default()
    }
}

/// The approvals that the rules of the branch count.
fn official(reviews: &[Value], reviewers: &[Reviewer]) -> u32 {
    let counts = |who: &Reviewer| {
        who.state == ReviewState::Approved
            && reviews.iter().any(|r| {
                r["state"] == "APPROVED"
                    && flag(r, "official")
                    && !flag(r, "dismissed")
                    && r["user"]["login"] == who.user.username
            })
    };
    let given = reviewers.iter().filter(|r| counts(r)).count();
    given.try_into().unwrap_or(u32::MAX)
}

/// The review of the user that is valid now.
fn review_of<'a>(reviews: &'a [Value], me: &str) -> Option<&'a Value> {
    let mine = |r: &&Value| r["user"]["login"] == me && !flag(r, "dismissed");
    let opinion = |r: &&Value| r["state"] == "APPROVED" || r["state"] == "REQUEST_CHANGES";
    let all = || reviews.iter().rev().filter(mine);
    all()
        .find(opinion)
        .or_else(|| all().find(|r| r["state"] == "COMMENT"))
}

fn summary(
    v: &Value,
    reviews: &[Value],
    statuses: &[Value],
    target: &Value,
    me: &str,
) -> PullSummary {
    let reviewers = reviewers(v, reviews);
    let state = state_of(v, flag(v, "merged"));
    let draft = is_draft(v);
    let author = user(&v["user"]);
    let my_review = reviewers
        .iter()
        .find(|r| r.user.username == me && author.username != me)
        .map(|r| r.state);
    let required = count(target, "required_approvals");
    let checks: Vec<PipelineJob> = statuses.iter().map(|s| status(s, None).1).collect();
    let pull = PullSummary {
        reference: PullRef {
            project: text(&v["base"]["repo"], "full_name"),
            number: v["number"].as_u64().unwrap_or_default(),
        },
        title: text(v, "title"),
        url: text(v, "html_url"),
        state,
        draft,
        created_at: time(v, "created_at").unwrap_or_default(),
        updated_at: time(v, "updated_at").unwrap_or_default(),
        source_branch: text(&v["head"], "ref"),
        target_branch: text(&v["base"], "ref"),
        head_sha: text(&v["head"], "sha"),
        labels: labels(v),
        pipeline: (!checks.is_empty()).then(|| stage_state(&checks)),
        // Also while the server is still working it out: see `checked`.
        conflicts: state == PullState::Open && !draft && !flag(v, "mergeable"),
        approved: if required > 0 {
            official(reviews, &reviewers) >= required
        } else {
            reviewers.iter().any(|r| r.state == ReviewState::Approved)
        },
        comments: count(v, "comments"),
        outdated_review: my_review.is_some_and(|r| r != ReviewState::Pending)
            && review_of(reviews, me).is_some_and(|r| flag(r, "stale")),
        my_review,
        author,
        reviewers,
        ..PullSummary::default()
    };
    PullSummary {
        mergeable: blockers(&pull, reviews, statuses, target).is_empty(),
        ..pull
    }
}

fn blockers(
    pull: &PullSummary,
    reviews: &[Value],
    statuses: &[Value],
    target: &Value,
) -> Vec<MergeBlocker> {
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
    if official(reviews, &pull.reviewers) < count(target, "required_approvals") {
        out.push(MergeBlocker::Approvals);
    }
    if flag(target, "enable_status_check") {
        match required_checks(statuses, target) {
            RunState::Success | RunState::Skipped => {}
            RunState::Pending | RunState::Running => out.push(MergeBlocker::PipelineRunning),
            _ => out.push(MergeBlocker::PipelineFailed),
        }
    }
    out
}

/// Only the checks that the rules of the branch ask for. One that did not start yet is pending.
fn required_checks(statuses: &[Value], target: &Value) -> RunState {
    let wanted: Vec<&str> = list(target, "status_check_contexts")
        .filter_map(Value::as_str)
        .collect();
    let matches = |s: &Value, pattern: &str| {
        s["context"]
            .as_str()
            .is_some_and(|context| fits(pattern, context))
    };
    let missing = wanted
        .iter()
        .any(|pattern| !statuses.iter().any(|s| matches(s, pattern)));
    if missing {
        return RunState::Pending;
    }
    let checks: Vec<PipelineJob> = statuses
        .iter()
        .filter(|s| wanted.is_empty() || wanted.iter().any(|pattern| matches(s, pattern)))
        .map(|s| PipelineJob {
            // Even a warning stops the merge.
            allow_failure: false,
            ..status(s, None).1
        })
        .collect();
    stage_state(&checks)
}

/// `*` is any text.
fn fits(pattern: &str, text: &str) -> bool {
    let Some((start, rest)) = pattern.split_once('*') else {
        return pattern == text;
    };
    text.strip_prefix(start).is_some_and(|text| {
        text.char_indices()
            .map(|(at, _)| at)
            .chain([text.len()])
            .any(|at| fits(rest, &text[at..]))
    })
}

fn squash_rule(repository: &Value) -> SquashRule {
    let other = STYLES.iter().any(|(rule, _)| flag(repository, rule));
    match (flag(repository, "allow_squash_merge"), other) {
        (true, false) => SquashRule::Always,
        (false, _) => SquashRule::Never,
        (true, true) => SquashRule::Optional,
    }
}

const STYLES: [(&str, &str); 4] = [
    ("allow_merge_commits", "merge"),
    ("allow_rebase", "rebase"),
    ("allow_rebase_explicit", "rebase-merge"),
    ("allow_fast_forward_only_merge", "fast-forward-only"),
];

/// Without squash, the one the repository prefers among the others.
fn merge_style(repository: &Value, squash: bool) -> &'static str {
    if squash {
        return "squash";
    }
    let allowed = || {
        STYLES
            .iter()
            .filter(|(rule, _)| flag(repository, rule))
            .map(|(_, style)| *style)
    };
    allowed()
        .find(|style| repository["default_merge_style"] == *style)
        .or_else(|| allowed().next())
        .unwrap_or("merge")
}

/// A run or a job. The states of older servers are already the conclusion.
fn action_state(v: &Value) -> RunState {
    match v["status"].as_str() {
        Some("success") => RunState::Success,
        Some("failure") => RunState::Failed,
        Some("cancelled") => RunState::Canceled,
        Some("skipped") => RunState::Skipped,
        Some("running") => RunState::Running,
        _ => check_state(v),
    }
}

/// The file it is written in.
fn workflow(run: &Value) -> String {
    let path = text(run, "path");
    let file = path.split('@').next().unwrap_or_default();
    match file.rsplit('/').next() {
        Some(name) if !name.is_empty() => name.to_owned(),
        _ => some_text(run, "workflow_id").unwrap_or_else(|| text(run, "display_title")),
    }
}

/// What did not start yet has a date from the beginning of time.
fn started(v: &Value, key: &str) -> Option<i64> {
    time(v, key).filter(|at| *at > 0)
}

/// What a service said about a commit, and the group it goes in. Gitea Actions says
/// `workflow / job (event)`.
fn status(v: &Value, site: Option<&Url>) -> (String, PipelineJob) {
    let context = text(v, "context");
    let state = v["status"].as_str().or_else(|| v["state"].as_str());
    // A workflow without a name leaves only the bar in some servers.
    let shown = context.strip_prefix("/ ").unwrap_or(&context);
    let (group, name) = shown.split_once(" / ").unwrap_or(("Status", shown));
    let target = text(v, "target_url");
    let job = PipelineJob {
        name: name.to_owned(),
        state: match state {
            Some("success") => RunState::Success,
            Some("failure" | "error" | "warning") => RunState::Failed,
            Some("skipped") => RunState::Skipped,
            _ => RunState::Pending,
        },
        allow_failure: state == Some("warning"),
        // The ones of the server itself have only the path.
        url: match site {
            Some(site) if target.starts_with('/') => {
                site.join(&target).map(String::from).unwrap_or_default()
            }
            _ => target,
        },
        started_at: started(v, "created_at"),
        // There is no log to ask for.
        id: format!("status:{context}"),
        ..PipelineJob::default()
    };
    (group.to_owned(), job)
}

fn stages<'a>(
    statuses: impl Iterator<Item = &'a Value>,
    site: &Url,
) -> impl Iterator<Item = PipelineStage> {
    let mut out: Vec<(String, Vec<PipelineJob>)> = Vec::new();
    for (group, job) in statuses.map(|v| status(v, Some(site))) {
        match out.iter_mut().find(|(name, _)| *name == group) {
            Some((_, jobs)) => jobs.push(job),
            None => out.push((group, vec![job])),
        }
    }
    out.into_iter().map(|(name, jobs)| stage(name, jobs))
}

fn comment(v: &Value) -> PullComment {
    let (created, updated) = (time(v, "created_at"), time(v, "updated_at"));
    PullComment {
        id: id(&v["id"]),
        author: user(&v["user"]),
        body: text(v, "body"),
        created_at: created.unwrap_or_default(),
        // Resolving a conversation also changes the date.
        edited: updated > created && !v["resolver"].is_object(),
        system: false,
    }
}

/// A comment that nobody can answer in place.
fn single(v: &Value) -> PullThread {
    let comment = comment(v);
    PullThread {
        id: comment.id.clone(),
        comments: vec![comment],
        ..PullThread::default()
    }
}

/// Conversations are the comments of the same line, as in the pages of the site.
fn threads(comments: &[&Value], can_resolve: bool) -> Vec<PullThread> {
    let mut out: Vec<PullThread> = Vec::new();
    let mut known: HashMap<(String, Option<u32>, Option<u32>), usize> = HashMap::new();
    for v in comments {
        let line = |key: &str| Some(count(v, key)).filter(|n| *n > 0);
        let path = text(v, "path");
        let new_line = line("position");
        let old_line = line("original_position").filter(|_| new_line.is_none());
        let at = *known
            .entry((path.clone(), old_line, new_line))
            .or_insert_with(|| {
                let on = new_line.map(Line::New).or_else(|| old_line.map(Line::Old));
                let comment = v["id"].as_u64().unwrap_or_default();
                out.push(PullThread {
                    id: match on {
                        Some(line) => ThreadId {
                            comment,
                            line,
                            path: &path,
                        }
                        .to_string(),
                        None => comment.to_string(),
                    },
                    resolvable: can_resolve,
                    can_reply: on.is_some(),
                    place: Some(ThreadPlace {
                        path,
                        old_line,
                        new_line,
                    }),
                    ..PullThread::default()
                });
                out.len() - 1
            });
        if let Some(thread) = out.get_mut(at) {
            thread.resolved |= v["resolver"].is_object();
            thread.comments.push(comment(v));
        }
    }
    out
}

fn file(v: &Value, patches: &mut HashMap<String, Changed>) -> PullFile {
    let path = text(v, "filename");
    let found = patches.remove(&path).unwrap_or_default();
    let change = match v["status"].as_str() {
        Some("added" | "copied") => FileChange::Added,
        Some("deleted" | "removed") => FileChange::Removed,
        Some("renamed") => FileChange::Renamed,
        _ => FileChange::Modified,
    };
    PullFile {
        // Older servers do not tell it with the file.
        old_path: some_text(v, "previous_filename")
            .or(found.old_path)
            .unwrap_or_else(|| path.clone()),
        additions: count(v, "additions"),
        deletions: count(v, "deletions"),
        // Nothing to show in a file that only changed its name.
        patch: found.patch.or_else(|| {
            (change == FileChange::Renamed && count(v, "changes") == 0).then(String::new)
        }),
        path,
        change,
    }
}

#[async_trait]
impl Forge for Gitea {
    async fn test(&self) -> Result<ForgeTest> {
        let v = self.get("user", &[]).await?;
        if v["login"].as_str().is_none() {
            return Err(unexpected());
        }
        let one = [("limit", "1")];
        let version = self.told_version().await?;
        let probes = [
            ("write:repository", "repos/search"),
            ("write:issue", "repos/issues/search"),
            ("read:notification", "notifications"),
        ];
        // It does not tell what the token may do. Reading is all that can be tried without changing.
        let mut missing_scopes = Vec::new();
        for (scope, path) in probes {
            match self.get(path, &one).await {
                Err(e) if e.code == ErrorCode::PermissionDenied => {
                    missing_scopes.push(scope.to_owned());
                }
                r => drop(r?),
            }
        }
        Ok(ForgeTest {
            user: user(&v),
            version: Some(version).filter(|v| !v.is_empty()),
            token_expires_on: None,
            scopes: Vec::new(),
            missing_scopes,
        })
    }

    async fn username(&self) -> Result<String> {
        Ok(self.me().await?.username.clone())
    }

    async fn pulls(&self, filter: &PullFilter) -> Result<PullPage> {
        let project = filter
            .project
            .as_deref()
            .map(str::trim)
            .filter(|p| !p.is_empty());
        let state = match filter.state {
            PullState::Open => "open",
            PullState::Closed | PullState::Merged => "closed",
        };
        let typed = filter.text.trim();
        let mut query = vec![("type", "pulls"), ("state", state)];
        if !typed.is_empty() {
            query.push(("q", typed));
        }
        let wanted = |v: &Value| {
            let state = state_of(v, flag(&v["pull_request"], "merged"));
            state == filter.state && project.is_none_or(|p| key_of(v).0.eq_ignore_ascii_case(p))
        };
        if project.is_none() && filter.role == PullRole::Any {
            // It would be everything that is public: the search cannot join the relations in one.
            let mut out: Vec<PullSummary> = Vec::new();
            for relation in ["created", "assigned", "review_requested", "reviewed"] {
                let mut query = query.clone();
                query.push((relation, "true"));
                let (found, _) = self.page("repos/issues/search", &query, 1).await?;
                for pull in found.iter().filter(|v| wanted(v)).map(listed) {
                    if !out.iter().any(|p| p.reference == pull.reference) {
                        out.push(pull);
                    }
                }
            }
            out.sort_by_key(|p| std::cmp::Reverse(p.updated_at));
            return Ok(PullPage {
                items: out,
                next: None,
            });
        }
        let me = self.me().await?;
        let mut path = "repos/issues/search".to_owned();
        match (filter.role, project) {
            // Only the search of every project knows the reviewers.
            (PullRole::Reviewer, project) => {
                query.push(("review_requested", "true"));
                if let Some((owner, _)) = project.and_then(|p| p.split_once('/')) {
                    query.push(("owner", owner));
                }
            }
            (role, Some(project)) => {
                path = format!("{}/issues", repo(project)?);
                match role {
                    PullRole::Author => query.push(("created_by", &me.username)),
                    PullRole::Assignee => query.push(("assigned_by", &me.username)),
                    _ => {}
                }
            }
            (PullRole::Author, None) => query.push(("created", "true")),
            (_, None) => query.push(("assigned", "true")),
        }
        let (items, next) = self
            .filtered(&path, &query, filter.cursor.as_deref(), wanted)
            .await?;
        let items = items
            .iter()
            .map(|v| PullSummary {
                my_review: (filter.role == PullRole::Reviewer).then_some(ReviewState::Pending),
                ..listed(v)
            })
            .collect();
        Ok(PullPage { items, next })
    }

    async fn my_pulls(&self, role: PullRole) -> Result<Vec<PullSummary>> {
        // A review takes the pull out of the requests; new commits after it still matter.
        let reviewer = role == PullRole::Reviewer;
        let (first, second) = if reviewer {
            ("review_requested", "reviewed")
        } else {
            ("created", "assigned")
        };
        let me = &self.me().await?.username;
        let (asked, more) = futures::try_join!(self.collect(first), self.collect(second))?;
        let mut found: Vec<(PullSummary, bool)> = asked.into_iter().map(|p| (p, true)).collect();
        for pull in more {
            let own = reviewer && pull.author.username == *me;
            if !own && !found.iter().any(|(p, _)| p.reference == pull.reference) {
                found.push((pull, false));
            }
        }
        stream::iter(found)
            .map(|(pull, asked)| async move {
                // Only what the user is responsible for waits for an answer.
                let mut pull = self.enrich(pull, !reviewer).await?;
                if reviewer && asked {
                    // Asked of a team of the user: there is no request with their name.
                    pull.my_review = Some(ReviewState::Pending);
                }
                Ok(pull)
            })
            .buffered(PARALLEL)
            .try_collect()
            .await
    }

    async fn mentions(&self) -> Result<Vec<ForgeMention>> {
        match self.unread().await {
            // The token has no scope for the notifications: at least the assigned issues.
            Err(e) if e.code == ErrorCode::PermissionDenied => {
                let found = self.addressed(None).await?;
                let assigned = found.iter().filter(|(_, assigned)| *assigned);
                Ok(assigned.map(|(issue, _)| self.mention(issue)).collect())
            }
            r => r,
        }
    }

    async fn pull(&self, pull: &PullRef) -> Result<PullDetail> {
        let Read {
            v,
            reviews,
            statuses,
            target,
            summary,
        } = self.read(pull).await?;
        let me = &self.me().await?.username;
        let repository = &v["base"]["repo"];
        let archived = flag(repository, "archived");
        let approvals_required = count(&target, "required_approvals");
        Ok(PullDetail {
            body: text(&v, "body"),
            assignees: list(&v, "assignees").map(user).collect(),
            approved_by: summary
                .reviewers
                .iter()
                .filter(|r| r.state == ReviewState::Approved)
                .map(|r| r.user.clone())
                .collect(),
            approvals_required,
            approvals_left: approvals_required
                .saturating_sub(official(&reviews, &summary.reviewers)),
            i_approved: summary.my_review == Some(ReviewState::Approved),
            can_approve: summary.author.username != *me && !archived,
            can_merge: !archived
                && target["user_can_merge"]
                    .as_bool()
                    .unwrap_or_else(|| flag(&repository["permissions"], "push")),
            password_to_approve: false,
            blockers: blockers(&summary, &reviews, &statuses, &target),
            pipeline: summary.pipeline.map(|_| PipelineRef {
                project: summary.reference.project.clone(),
                id: summary.head_sha.clone(),
            }),
            squash: repository["default_merge_style"] == "squash",
            squash_rule: squash_rule(repository),
            remove_branch: flag(repository, "default_delete_branch_after_merge"),
            auto_merge: self.is_scheduled(pull, &v).await?,
            changed_files: v["changed_files"].as_u64().and_then(|n| n.try_into().ok()),
            summary,
        })
    }

    async fn threads(&self, pull: &PullRef) -> Result<Vec<PullThread>> {
        let place = place(pull)?;
        let path = format!("{}/issues/{}/comments", repo(&pull.project)?, pull.number);
        let (comments, reviews) = futures::try_join!(self.get(&path, &[]), self.reviews(&place))?;
        let mut out: Vec<PullThread> = comments
            .as_array()
            .into_iter()
            .flatten()
            .map(single)
            .collect();
        // Most reviews have only comments in the code, which are the conversations.
        out.extend(
            reviews
                .iter()
                .filter(|r| r["state"] != "PENDING" && some_text(r, "body").is_some())
                .map(|r| {
                    let mut thread = single(r);
                    // Its number may be the same as the one of a comment.
                    thread.id = format!("review-{}", thread.id);
                    for comment in &mut thread.comments {
                        comment.id.clone_from(&thread.id);
                        comment.author = reviewer(r);
                        comment.created_at = time(r, "submitted_at").unwrap_or_default();
                        comment.edited = false;
                    }
                    thread
                }),
        );
        out.extend(self.conversations(&place, &reviews).await?);
        out.sort_by_key(|t| t.comments.first().map(|c| c.created_at));
        Ok(out)
    }

    async fn diff(&self, pull: &PullRef) -> Result<PullDiff> {
        let place = place(pull)?;
        // First: if commits arrive in between, the comments go to a commit that has the lines or are refused.
        let v = self.get(&place, &[]).await?;
        let files = format!("{place}/files");
        let whole = format!("api/v1/{place}.diff");
        let ((files, truncated), whole) =
            futures::try_join!(self.pages(&files, &[], PAGES), async {
                match self.http.download(&whole, &[], MAX_DIFF).await {
                    // Too big: the names of the files still help.
                    Err(e) if e.code == ErrorCode::InvalidInput => Ok(None),
                    r => r.map(Some),
                }
            },)?;
        let mut patches = whole
            .map(|answer| split_diff(&String::from_utf8_lossy(&answer.body)))
            .unwrap_or_default();
        let base = some_text(&v, "merge_base").unwrap_or_else(|| text(&v["base"], "sha"));
        Ok(PullDiff {
            files: files.iter().map(|f| file(f, &mut patches)).collect(),
            start_sha: base.clone(),
            base_sha: base,
            head_sha: text(&v["head"], "sha"),
            truncated,
        })
    }

    async fn pipeline(&self, pipeline: &PipelineRef) -> Result<Pipeline> {
        let (statuses, actions) = futures::try_join!(
            self.statuses(&pipeline.project, &pipeline.id),
            self.actions(&pipeline.project, &pipeline.id),
        )?;
        let known = actions.is_some();
        let own = |v: &&Value| {
            !known
                || !v["target_url"]
                    .as_str()
                    .is_some_and(|url| url.contains("/actions/runs/"))
        };
        let mut found = actions.unwrap_or_default();
        found.extend(stages(statuses.iter().filter(own), &self.site));
        let jobs: Vec<PipelineJob> = found.iter().flat_map(|s| s.jobs.clone()).collect();
        Ok(Pipeline {
            reference: pipeline.clone(),
            state: stage_state(&jobs),
            sha: pipeline.id.clone(),
            url: self.address(&format!("{}/commit/{}", pipeline.project, pipeline.id)),
            created_at: jobs
                .iter()
                .filter_map(|j| j.started_at)
                .min()
                .unwrap_or_default(),
            stages: found,
            ..Pipeline::default()
        })
    }

    async fn job_log(&self, project: &str, job: &str) -> Result<JobLog> {
        // Of another service, which keeps its own log.
        let Some((_, job)) = run_and_job(job) else {
            return Ok(JobLog::default());
        };
        let path = format!("api/v1/{}/actions/jobs/{job}/logs", repo(project)?);
        match self.http.download(&path, &[], MAX_LOG).await {
            Ok(answer) => {
                let (text, truncated) = job_log(&String::from_utf8_lossy(&answer.body));
                Ok(JobLog { text, truncated })
            }
            // It did not start yet, or the log was already deleted.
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
        let place = place(pull)?;
        match action {
            PullAction::Comment { body } => {
                let path = format!("{}/issues/{}/comments", repo(&pull.project)?, pull.number);
                let body = json!({ "body": body });
                self.change(Method::POST, &path, &body).await.map(drop)
            }
            PullAction::CommentLine {
                body,
                path,
                old_path,
                old_line,
                new_line,
                head_sha,
                ..
            } => {
                let (path, line) = match (new_line, old_line) {
                    (Some(line), _) => (path, Line::New(*line)),
                    (None, Some(line)) => (old_path, Line::Old(*line)),
                    (None, None) => return Err(Error::invalid("the line is not known")),
                };
                self.comment_line(pull, Some(head_sha), path, line, body)
                    .await
            }
            PullAction::Reply { thread, body } => self.reply(pull, thread, body).await,
            PullAction::Resolve { thread, resolved } => {
                let comment = ThreadId::parse(thread)?.comment;
                let verb = if *resolved { "resolve" } else { "unresolve" };
                let path = format!("{}/pulls/comments/{comment}/{verb}", repo(&pull.project)?);
                self.change(Method::POST, &path, &json!({})).await.map(drop)
            }
            PullAction::Approve { head_sha } => {
                self.review(pull, "APPROVED", Some(head_sha), "").await
            }
            PullAction::RequestChanges { body } => {
                self.review(pull, "REQUEST_CHANGES", None, body).await
            }
            PullAction::Unapprove => {
                let reviews = self.reviews(&place).await?;
                let mine = review_of(&reviews, &self.me().await?.username)
                    .filter(|r| r["state"] == "APPROVED")
                    .ok_or_else(|| Error::new(ErrorCode::Conflict, "there is no approval"))?;
                let path = format!("api/v1/{place}/reviews/{}", id(&mine["id"]));
                self.http.delete(&path).await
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
            PullAction::CancelAutoMerge => self.http.delete(&format!("api/v1/{place}/merge")).await,
            PullAction::SetOpen { open } => {
                let state = if *open { "open" } else { "closed" };
                let body = json!({ "state": state });
                self.change(Method::PATCH, &place, &body).await.map(drop)
            }
            PullAction::SetDraft { draft } => {
                let title = text(&self.get(&place, &[]).await?, "title");
                let new = match (draft, without_draft(&title)) {
                    (true, None) => format!("WIP: {title}"),
                    (false, Some(rest)) => rest.to_owned(),
                    _ => return Ok(()),
                };
                let body = json!({ "title": new });
                self.change(Method::PATCH, &place, &body).await.map(drop)
            }
        }
    }

    async fn run_job(&self, project: &str, job: &str, action: JobAction) -> Result<()> {
        let Some((run, job)) = run_and_job(job).filter(|_| action == JobAction::Retry) else {
            return Err(Error::new(
                ErrorCode::Unsupported,
                "Gitea cannot do this to a single job",
            ));
        };
        let path = format!("{}/actions/runs/{run}/jobs/{job}/rerun", repo(project)?);
        self.change(Method::POST, &path, &json!({})).await.map(drop)
    }
}

impl Gitea {
    /// A page of what is `wanted`, which part of the servers cannot be asked for. The cursor is a page
    /// number.
    async fn filtered(
        &self,
        path: &str,
        query: &[(&str, &str)],
        cursor: Option<&str>,
        wanted: impl Fn(&Value) -> bool,
    ) -> Result<(Vec<Value>, Option<String>)> {
        let first: usize = match cursor {
            Some(cursor) => cursor
                .parse()
                .ok()
                .filter(|n| *n > 0)
                .ok_or_else(|| Error::invalid("invalid page"))?,
            None => 1,
        };
        let mut next = None;
        for number in first..first.saturating_add(SKIPPED) {
            let (mut found, more) = self.page(path, query, number).await?;
            found.retain(|v| wanted(v));
            next = more.then(|| number.saturating_add(1).to_string());
            if !found.is_empty() || !more {
                return Ok((found, next));
            }
        }
        Ok((Vec::new(), next))
    }
}

/// From the id of a job of Gitea Actions.
fn run_and_job(id: &str) -> Option<(u64, u64)> {
    let (run, job) = id.split_once(['-', ':'])?;
    Some((run.parse().ok()?, job.parse().ok()?))
}

#[cfg(test)]
#[path = "gitea_tests.rs"]
mod tests;

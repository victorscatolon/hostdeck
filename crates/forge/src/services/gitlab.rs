//! GitLab, through GraphQL for the lists, which would need one request per pull in REST, and REST
//! for the rest.
use crate::service::{AccountConfig, Forge, NewToken, stage_state};
use crate::text::{changed_lines, job_log};
use crate::value::{count, flag, id, list, some_text, text, time};
use async_trait::async_trait;
use futures::{StreamExt, TryStreamExt, stream};
use hostdeck_client::{Auth, Http, HttpOptions, segment};
use hostdeck_core::forge::*;
use hostdeck_core::{Error, ErrorCode, Result, Secret};
use serde_json::{Value, json};
use std::sync::atomic::{AtomicBool, Ordering};
use tokio::sync::OnceCell;
use url::Url;

const PAGE: u32 = 30;
/// Pages of the user's own pulls: beyond that the first page is no longer a summary.
const MY_PAGES: usize = 3;
const REST_PAGES: usize = 10;
/// Of a log. Only its end is shown.
const MAX_LOG: usize = 32 * 1024 * 1024;
const PARALLEL: usize = 4;

mod work;

/// The user of the token.
struct Me {
    username: String,
    /// How their commits may be signed.
    signatures: Vec<String>,
}

pub struct Gitlab {
    http: Http,
    me: OnceCell<Me>,
    /// The server does not know the newer fields of `query`.
    old: AtomicBool,
}

impl Gitlab {
    pub fn new(config: AccountConfig) -> Result<Self> {
        let token = config
            .token
            .ok_or_else(|| Error::new(ErrorCode::AuthFailed, "the account has no token"))?;
        let mut options = HttpOptions::new(config.account.url, Auth::Bearer(token));
        options.channels = config.channels;
        options.ca_cert_path = config.account.ca_cert_path;
        options.allow_plain_http = config.account.allow_plain_http;
        Ok(Self {
            http: Http::new(options)?,
            me: OnceCell::new(),
            old: AtomicBool::new(false),
        })
    }

    async fn rest(&self, path: &str, query: &[(&str, &str)]) -> Result<Value> {
        self.http.get(&format!("api/v4/{path}"), query).await
    }

    /// `None` when this version, plan or role does not have it.
    async fn optional(&self, path: &str) -> Result<Option<Value>> {
        match self.rest(path, &[]).await {
            Ok(value) => Ok(Some(value)),
            Err(e) if matches!(e.code, ErrorCode::NotFound | ErrorCode::PermissionDenied) => {
                Ok(None)
            }
            Err(e) => Err(e),
        }
    }

    async fn all(&self, path: &str) -> Result<Vec<Value>> {
        let path = format!("api/v4/{path}");
        let pages = self
            .http
            .get_pages(&path, &[("per_page", "100")], REST_PAGES);
        Ok(pages.await?.items)
    }

    async fn myself(&self) -> Result<&Me> {
        self.me
            .get_or_try_init(|| async {
                let v = self.rest("user", &[]).await?;
                let keys = ["name", "email", "commit_email", "public_email"];
                Ok(Me {
                    username: text(&v, "username"),
                    signatures: keys.iter().filter_map(|k| some_text(&v, k)).collect(),
                })
            })
            .await
    }

    async fn me(&self) -> Result<&str> {
        self.myself().await.map(|me| me.username.as_str())
    }

    async fn graphql(&self, query: &str, variables: &Value) -> Result<Value> {
        let body = json!({ "query": query, "variables": variables });
        let mut answer = self.http.post("api/graphql", &body).await?;
        if let Some(message) = answer["errors"][0]["message"].as_str() {
            let code = if message.contains("doesn't exist on type") {
                ErrorCode::Unsupported
            } else {
                ErrorCode::InvalidInput
            };
            return Err(Error::new(code, self.http.redact(message)));
        }
        Ok(answer["data"].take())
    }

    /// A mutation of a merge request. `extra` goes in the input, declared in `declared`.
    async fn mutate(
        &self,
        pull: &PullRef,
        name: &str,
        declared: &str,
        extra: &str,
        value: Value,
    ) -> Result<()> {
        let query = format!(
            "mutation($path: ID!, $iid: String!{declared}) {{ \
             done: {name}(input: {{ projectPath: $path, iid: $iid{extra} }}) {{ errors }} }}"
        );
        let mut variables = json!({ "path": pull.project, "iid": pull.number.to_string() });
        if !value.is_null() {
            variables["value"] = value;
        }
        let data = self.graphql(&query, &variables).await?;
        match data["done"]["errors"][0].as_str() {
            Some(message) => Err(Error::invalid(self.http.redact(message))),
            None => Ok(()),
        }
    }

    /// GitLab answers 401 both to a refused token and to someone who may not do that.
    async fn refused(&self, error: Error) -> Error {
        if error.code == ErrorCode::AuthFailed && self.rest("user", &[]).await.is_ok() {
            return Error::new(ErrorCode::PermissionDenied, error.message);
        }
        error
    }

    async fn apply(
        &self,
        pull: &PullRef,
        action: &PullAction,
        password: Option<&Secret>,
    ) -> Result<()> {
        let place = format!("api/v4/{}", place(pull));
        let post = async |path: &str, body: Value| {
            let path = format!("{place}/{path}");
            self.http.post(&path, &body).await.map(drop)
        };
        match action {
            PullAction::Comment { body } => post("notes", json!({ "body": body })).await,
            PullAction::CommentLine {
                body,
                path,
                old_path,
                old_line,
                new_line,
                base_sha,
                start_sha,
                head_sha,
            } => {
                let position = json!({
                    "position_type": "text",
                    "base_sha": base_sha,
                    "start_sha": start_sha,
                    "head_sha": seen(head_sha)?,
                    "old_path": old_path,
                    "new_path": path,
                    "old_line": old_line,
                    "new_line": new_line,
                });
                post("discussions", json!({ "body": body, "position": position })).await
            }
            PullAction::Reply { thread, body } => {
                let path = format!("discussions/{}/notes", segment(thread));
                post(&path, json!({ "body": body })).await
            }
            PullAction::Resolve { thread, resolved } => {
                let path = format!("{place}/discussions/{}", segment(thread));
                let body = json!({ "resolved": resolved });
                self.http.put(&path, &body).await.map(drop)
            }
            PullAction::Approve { head_sha } => {
                let mut body = json!({ "sha": seen(head_sha)? });
                if let Some(password) = password {
                    body["approval_password"] = password.expose().into();
                }
                post("approve", body).await
            }
            PullAction::Unapprove => post("unapprove", json!({})).await,
            PullAction::RequestChanges { body } => {
                self.mutate(pull, "mergeRequestRequestChanges", "", "", Value::Null)
                    .await?;
                // Last: repeating the first is harmless, and a comment would come twice.
                post("notes", json!({ "body": body })).await
            }
            PullAction::Merge {
                head_sha,
                squash,
                remove_branch,
                when_ready,
            } => {
                let mut body = json!({
                    "sha": seen(head_sha)?,
                    "squash": squash,
                    "should_remove_source_branch": remove_branch,
                });
                if *when_ready {
                    // The second is the name before 17.11. A server ignores the one it does not know,
                    // and without either it would merge now.
                    body["auto_merge"] = true.into();
                    body["merge_when_pipeline_succeeds"] = true.into();
                }
                let path = format!("{place}/merge");
                self.http.put(&path, &body).await.map(drop)
            }
            PullAction::CancelAutoMerge => {
                post("cancel_merge_when_pipeline_succeeds", json!({})).await
            }
            PullAction::SetOpen { open } => {
                let event = if *open { "reopen" } else { "close" };
                let body = json!({ "state_event": event });
                self.http.put(&place, &body).await.map(drop)
            }
            PullAction::SetDraft { draft } => {
                self.mutate(
                    pull,
                    "mergeRequestSetDraft",
                    ", $value: Boolean!",
                    ", draft: $value",
                    (*draft).into(),
                )
                .await
            }
        }
    }

    /// One page of a connection of merge requests.
    async fn page(&self, filter: &PullFilter, owner: &Owner<'_>) -> Result<PullPage> {
        let variables = json!({
            "path": owner.project(),
            "state": match filter.state {
                PullState::Open => "opened",
                PullState::Closed => "closed",
                PullState::Merged => "merged",
            },
            "text": Some(filter.text.trim()).filter(|t| !t.is_empty()),
            "after": filter.cursor,
        });
        let old = self.old.load(Ordering::Relaxed);
        let data = match self.graphql(&query(owner, old), &variables).await {
            Err(e) if e.code == ErrorCode::Unsupported && !old => {
                let data = self.graphql(&query(owner, true), &variables).await?;
                self.old.store(true, Ordering::Relaxed);
                data
            }
            r => r?,
        };
        let holder = &data["holder"];
        if holder.is_null() {
            return Err(match owner {
                Owner::Project(path) => Error::not_found(path),
                Owner::Me(..) => Error::new(ErrorCode::AuthFailed, "the token was not accepted"),
            });
        }
        let me = self.me().await?;
        let pulls = &holder["pulls"];
        Ok(PullPage {
            items: list(pulls, "nodes")
                .map(|v| self.graphql_pull(v, me))
                .collect(),
            next: flag(&pulls["pageInfo"], "hasNextPage")
                .then(|| some_text(&pulls["pageInfo"], "endCursor"))
                .flatten(),
        })
    }

    /// Everything the token can see. GraphQL has no such list.
    async fn everything(&self, filter: &PullFilter) -> Result<PullPage> {
        let page: u32 = match &filter.cursor {
            Some(cursor) => cursor
                .parse()
                .map_err(|_| Error::invalid("invalid cursor"))?,
            None => 1,
        };
        let (size, number) = (PAGE.to_string(), page.to_string());
        let mut query = vec![
            ("scope", "all"),
            ("order_by", "updated_at"),
            ("per_page", size.as_str()),
            ("page", number.as_str()),
            (
                "state",
                match filter.state {
                    PullState::Open => "opened",
                    PullState::Closed => "closed",
                    PullState::Merged => "merged",
                },
            ),
        ];
        let words = filter.text.trim();
        if !words.is_empty() {
            query.push(("search", words));
        }
        let answer = self.rest("merge_requests", &query).await?;
        let found = answer.as_array().ok_or_else(unexpected)?;
        let me = self.me().await?;
        Ok(PullPage {
            next: (found.len() == PAGE as usize).then(|| (page + 1).to_string()),
            items: found.iter().map(|v| self.rest_pull(v, me)).collect(),
        })
    }

    fn user(&self, v: &Value) -> ForgeUser {
        let avatar = some_text(v, "avatarUrl").or_else(|| some_text(v, "avatar_url"));
        ForgeUser {
            username: text(v, "username"),
            name: text(v, "name"),
            // GraphQL gives the path alone.
            avatar_url: avatar
                .and_then(|a| self.http.base().join(&a).ok())
                .filter(|a| a.origin() == self.http.base().origin())
                .map(Into::into),
        }
    }

    fn graphql_pull(&self, v: &Value, me: &str) -> PullSummary {
        let reviewers: Vec<Reviewer> = list(&v["reviewers"], "nodes")
            .map(|r| {
                let mine = &r["mergeRequestInteraction"];
                Reviewer {
                    user: self.user(r),
                    state: match mine["reviewState"].as_str() {
                        Some(state) => review_state(state),
                        None if flag(mine, "approved") => ReviewState::Approved,
                        None if flag(mine, "reviewed") => ReviewState::Commented,
                        None => ReviewState::Pending,
                    },
                }
            })
            .collect();
        let threads = count(v, "resolvableDiscussionsCount");
        PullSummary {
            reference: PullRef {
                project: text(&v["targetProject"], "fullPath"),
                number: id(&v["iid"]).parse().unwrap_or_default(),
            },
            title: text(v, "title"),
            url: text(v, "webUrl"),
            state: pull_state(&v["state"]),
            draft: flag(v, "draft"),
            author: self.user(&v["author"]),
            created_at: time(v, "createdAt").unwrap_or_default(),
            updated_at: time(v, "updatedAt").unwrap_or_default(),
            source_branch: text(v, "sourceBranch"),
            target_branch: text(v, "targetBranch"),
            head_sha: text(v, "diffHeadSha"),
            labels: list(&v["labels"], "nodes")
                .map(|l| ForgeLabel {
                    name: text(l, "title"),
                    color: some_text(l, "color"),
                })
                .collect(),
            my_review: my_review(&reviewers, me),
            reviewers,
            pipeline: v["headPipeline"]["status"].as_str().map(run_state),
            conflicts: flag(v, "conflicts"),
            approved: flag(v, "approved"),
            mergeable: flag(v, "mergeable"),
            comments: count(v, "userNotesCount"),
            open_threads: threads.saturating_sub(count(v, "resolvedDiscussionsCount")),
            outdated_review: false,
            waiting_reply: false,
        }
    }

    fn rest_pull(&self, v: &Value, me: &str) -> PullSummary {
        let url = text(v, "web_url");
        let reviewers: Vec<Reviewer> = list(v, "reviewers")
            .map(|r| Reviewer {
                user: self.user(r),
                state: ReviewState::Pending,
            })
            .collect();
        PullSummary {
            reference: PullRef {
                project: self
                    .project_of(&url)
                    .unwrap_or_else(|| id(&v["project_id"])),
                number: v["iid"].as_u64().unwrap_or_default(),
            },
            title: text(v, "title"),
            url,
            state: pull_state(&v["state"]),
            draft: flag(v, "draft") || flag(v, "work_in_progress"),
            author: self.user(&v["author"]),
            created_at: time(v, "created_at").unwrap_or_default(),
            updated_at: time(v, "updated_at").unwrap_or_default(),
            source_branch: text(v, "source_branch"),
            target_branch: text(v, "target_branch"),
            head_sha: text(v, "sha"),
            labels: list(v, "labels")
                .filter_map(Value::as_str)
                .map(|name| ForgeLabel {
                    name: name.to_owned(),
                    color: None,
                })
                .collect(),
            my_review: my_review(&reviewers, me),
            reviewers,
            pipeline: v["head_pipeline"]["status"].as_str().map(run_state),
            conflicts: flag(v, "has_conflicts"),
            approved: false,
            mergeable: v["detailed_merge_status"] == "mergeable",
            comments: count(v, "user_notes_count"),
            open_threads: 0,
            outdated_review: false,
            waiting_reply: false,
        }
    }

    /// `group/app` from the address of one of its pages. The site may live below a path.
    fn project_of(&self, url: &str) -> Option<String> {
        let url = Url::parse(url).ok()?;
        let path = url.path().strip_prefix(self.http.base().path())?;
        Some(path.split_once("/-/")?.0.to_owned())
    }

    /// Conversations of a merge request or of an issue.
    async fn discussions(&self, place: &str) -> Result<Vec<PullThread>> {
        let found = self.all(&format!("{place}/discussions")).await?;
        Ok(found
            .iter()
            .map(|v| {
                let open = |n: &&Value| flag(n, "resolvable");
                let position = &v["notes"][0]["position"];
                let line = |key: &str| position[key].as_u64().and_then(|n| n.try_into().ok());
                PullThread {
                    id: text(v, "id"),
                    resolvable: list(v, "notes").any(|n| open(&n)),
                    can_reply: list(v, "notes").any(|n| !flag(n, "system")),
                    resolved: list(v, "notes").any(|n| open(&n))
                        && list(v, "notes").filter(open).all(|n| flag(n, "resolved")),
                    place: some_text(position, "new_path")
                        .or_else(|| some_text(position, "old_path"))
                        .map(|path| ThreadPlace {
                            path,
                            old_line: line("old_line"),
                            new_line: line("new_line"),
                        }),
                    comments: list(v, "notes")
                        .map(|n| PullComment {
                            id: id(&n["id"]),
                            author: self.user(&n["author"]),
                            body: text(n, "body"),
                            created_at: time(n, "created_at").unwrap_or_default(),
                            edited: !flag(n, "system") && !n["last_edited_at"].is_null(),
                            system: flag(n, "system"),
                        })
                        .collect(),
                }
            })
            .collect())
    }

    /// When the last commits arrived, or `None` if it cannot be told.
    async fn last_push(&self, pull: &PullRef) -> Result<Option<i64>> {
        let versions = self
            .optional(&format!("{}/versions?per_page=1", place(pull)))
            .await?;
        Ok(versions.and_then(|v| time(&v[0], "created_at")))
    }

    /// When this user last reviewed; only newer servers tell.
    async fn reviewed_at(&self, pull: &PullRef, me: &str) -> Result<Option<i64>> {
        if self.old.load(Ordering::Relaxed) {
            return Ok(None);
        }
        let variables = json!({ "path": pull.project, "iid": pull.number.to_string() });
        let data = match self.graphql(REVIEWED_AT, &variables).await {
            // Without it the review is taken as current, instead of asking again for no reason.
            Err(e) if e.code == ErrorCode::Unsupported => return Ok(None),
            r => r?,
        };
        Ok(list(&data["project"]["mergeRequest"]["reviewers"], "nodes")
            .find(|r| r["username"] == me)
            .and_then(|r| time(&r["mergeRequestInteraction"], "updatedAt")))
    }

    async fn is_outdated(&self, pull: &PullSummary, me: &str) -> Result<bool> {
        if matches!(pull.my_review, None | Some(ReviewState::Pending)) {
            return Ok(false);
        }
        let (push, review) = futures::try_join!(
            self.last_push(&pull.reference),
            self.reviewed_at(&pull.reference, me)
        )?;
        Ok(push.zip(review).is_some_and(|(push, review)| push > review))
    }

    async fn is_waiting_reply(&self, pull: &PullSummary, me: &str) -> Result<bool> {
        if pull.open_threads == 0 {
            return Ok(false);
        }
        let threads = self.threads(&pull.reference).await?;
        Ok(threads.iter().any(|t| {
            let last = t.comments.iter().rfind(|c| !c.system);
            t.resolvable && !t.resolved && last.is_some_and(|c| c.author.username != me)
        }))
    }

    async fn collect(&self, field: &'static str) -> Result<Vec<PullSummary>> {
        let mut filter = PullFilter::default();
        let mut out = Vec::new();
        for _ in 0..MY_PAGES {
            let page = self.page(&filter, &Owner::Me(field, None)).await?;
            out.extend(page.items);
            filter.cursor = page.next;
            if filter.cursor.is_none() {
                break;
            }
        }
        Ok(out)
    }
}

/// Whose merge requests a query lists.
enum Owner<'a> {
    /// Field of `currentUser`, and the only project to bring.
    Me(&'static str, Option<&'a str>),
    Project(&'a str),
}

impl Owner<'_> {
    fn project(&self) -> Option<&str> {
        match self {
            Self::Me(_, project) => *project,
            Self::Project(path) => Some(path),
        }
    }
}

const REVIEWED_AT: &str = "query($path: ID!, $iid: String!) { project(fullPath: $path) { \
    mergeRequest(iid: $iid) { reviewers { nodes { username mergeRequestInteraction { updatedAt } } } } } }";

/// `old` leaves out what servers of some years ago do not have.
fn query(owner: &Owner, old: bool) -> String {
    let (declared, holder, field, only) = match owner {
        Owner::Me(field, None) => ("", "currentUser", *field, ""),
        Owner::Me(field, Some(_)) => (
            "$path: String, ",
            "currentUser",
            *field,
            "projectPath: $path, ",
        ),
        Owner::Project(_) => (
            "$path: ID!, ",
            "project(fullPath: $path)",
            "mergeRequests",
            "",
        ),
    };
    let review = if old {
        "approved reviewed"
    } else {
        "approved reviewed reviewState"
    };
    format!(
        "query({declared}$state: MergeRequestState, $text: String, $after: String) {{ holder: {holder} {{ \
         pulls: {field}({only}state: $state, search: $text, first: {PAGE}, after: $after, sort: UPDATED_DESC) {{ \
         pageInfo {{ hasNextPage endCursor }} nodes {{ iid title webUrl state draft createdAt updatedAt \
         sourceBranch targetBranch diffHeadSha conflicts approved mergeable userNotesCount \
         resolvableDiscussionsCount resolvedDiscussionsCount targetProject {{ fullPath }} \
         author {{ username name avatarUrl }} labels(first: 10) {{ nodes {{ title color }} }} \
         headPipeline {{ status }} reviewers(first: 10) {{ nodes {{ username name avatarUrl \
         mergeRequestInteraction {{ {review} }} }} }} }} }} }} }}"
    )
}

fn unexpected() -> Error {
    Error::new(ErrorCode::Unsupported, "unexpected answer from the server")
}

/// Without the commit the server would accept whatever is there now.
fn seen(sha: &str) -> Result<&str> {
    if sha.is_empty() {
        return Err(Error::invalid("the commit on the screen is not known"));
    }
    Ok(sha)
}

fn place(pull: &PullRef) -> String {
    format!(
        "projects/{}/merge_requests/{}",
        segment(&pull.project),
        pull.number
    )
}

fn my_review(reviewers: &[Reviewer], me: &str) -> Option<ReviewState> {
    reviewers
        .iter()
        .find(|r| r.user.username == me)
        .map(|r| r.state)
}

fn pull_state(v: &Value) -> PullState {
    match v.as_str() {
        Some("merged") => PullState::Merged,
        Some("closed") => PullState::Closed,
        // "locked" is a merge in progress.
        _ => PullState::Open,
    }
}

/// REST answers in lower case and GraphQL in capitals.
fn review_state(state: &str) -> ReviewState {
    match state.to_ascii_lowercase().as_str() {
        "approved" => ReviewState::Approved,
        "requested_changes" => ReviewState::ChangesRequested,
        "reviewed" => ReviewState::Commented,
        _ => ReviewState::Pending,
    }
}

fn run_state(status: &str) -> RunState {
    match status.to_ascii_lowercase().as_str() {
        "success" => RunState::Success,
        "failed" => RunState::Failed,
        "running" | "canceling" => RunState::Running,
        "canceled" => RunState::Canceled,
        "skipped" => RunState::Skipped,
        "manual" => RunState::Manual,
        _ => RunState::Pending,
    }
}

fn blockers(v: &Value, required: u32, left: u32) -> Vec<MergeBlocker> {
    let status = v["detailed_merge_status"].as_str().unwrap_or_default();
    let mut out = match status {
        "mergeable" => return Vec::new(),
        "draft_status" => vec![MergeBlocker::Draft],
        "conflict" | "broken_status" => vec![MergeBlocker::Conflicts],
        "ci_still_running" => vec![MergeBlocker::PipelineRunning],
        "ci_must_pass" => vec![MergeBlocker::PipelineFailed],
        "not_approved" => vec![MergeBlocker::Approvals],
        "requested_changes" => vec![MergeBlocker::ChangesRequested],
        "discussions_not_resolved" => vec![MergeBlocker::OpenThreads],
        "need_rebase" => vec![MergeBlocker::NeedsRebase],
        "not_open" => return vec![MergeBlocker::NotOpen],
        "unchecked" | "checking" | "preparing" | "approvals_syncing" => {
            vec![MergeBlocker::Checking]
        }
        // Before 15.6 there was only `merge_status`.
        "" if v["merge_status"] == "can_be_merged" => Vec::new(),
        _ => vec![MergeBlocker::Other],
    };
    // The service only tells the first reason.
    let mut also = |applies: bool, blocker| {
        if applies && !out.contains(&blocker) {
            out.push(blocker);
        }
    };
    also(flag(v, "draft"), MergeBlocker::Draft);
    also(flag(v, "has_conflicts"), MergeBlocker::Conflicts);
    also(required > 0 && left > 0, MergeBlocker::Approvals);
    also(
        v["blocking_discussions_resolved"] == false,
        MergeBlocker::OpenThreads,
    );
    out
}

fn job(v: &Value, project: &str) -> PipelineJob {
    let child = &v["downstream_pipeline"];
    PipelineJob {
        id: id(&v["id"]),
        name: text(v, "name"),
        state: v["status"].as_str().map(run_state).unwrap_or_default(),
        allow_failure: flag(v, "allow_failure"),
        url: text(v, "web_url"),
        started_at: time(v, "started_at"),
        duration_secs: v["duration"].as_f64(),
        child: child.is_object().then(|| PipelineRef {
            project: some_id(&child["project_id"]).unwrap_or_else(|| project.to_owned()),
            id: id(&child["id"]),
        }),
    }
}

fn file(v: &Value) -> PullFile {
    let (path, old_path) = (text(v, "new_path"), text(v, "old_path"));
    let patch = some_text(v, "diff");
    let (additions, deletions) = patch.as_deref().map(changed_lines).unwrap_or_default();
    PullFile {
        change: if flag(v, "new_file") {
            FileChange::Added
        } else if flag(v, "deleted_file") {
            FileChange::Removed
        } else if flag(v, "renamed_file") {
            FileChange::Renamed
        } else {
            FileChange::Modified
        },
        // Nothing to show in a file that only changed its name.
        patch: patch
            .or_else(|| (flag(v, "renamed_file") && !flag(v, "too_large")).then(String::new)),
        path,
        old_path,
        additions,
        deletions,
    }
}

fn some_id(v: &Value) -> Option<String> {
    Some(id(v)).filter(|s| !s.is_empty())
}

/// Stages in the order they run, which is the one the jobs were created in.
fn stages(mut jobs: Vec<Value>, project: &str) -> Vec<PipelineStage> {
    jobs.sort_by_key(|j| j["id"].as_u64());
    let mut out: Vec<PipelineStage> = Vec::new();
    for v in &jobs {
        let name = text(v, "stage");
        let at = out.iter().position(|s| s.name == name).unwrap_or_else(|| {
            out.push(PipelineStage {
                name,
                ..PipelineStage::default()
            });
            out.len() - 1
        });
        out[at].jobs.push(job(v, project));
    }
    for stage in &mut out {
        stage.state = stage_state(&stage.jobs);
    }
    out
}

#[async_trait]
impl Forge for Gitlab {
    async fn test(&self) -> Result<ForgeTest> {
        let user = self.rest("user", &[]).await?;
        if user["username"].as_str().is_none() {
            return Err(unexpected());
        }
        let (token, metadata) = futures::try_join!(
            self.optional("personal_access_tokens/self"),
            self.optional("metadata"),
        )?;
        let token = token.unwrap_or_default();
        let version = match metadata {
            Some(v) => some_text(&v, "version"),
            // Before 15.2.
            None => self
                .optional("version")
                .await?
                .and_then(|v| some_text(&v, "version")),
        };
        let scopes: Vec<String> = list(&token, "scopes")
            .filter_map(Value::as_str)
            .map(ToOwned::to_owned)
            .collect();
        // Only `read_api` for sure falls short: a fine-grained token has no such list.
        let short = scopes.iter().any(|s| s == "read_api") && !scopes.iter().any(|s| s == "api");
        Ok(ForgeTest {
            user: self.user(&user),
            version,
            token_expires_on: some_text(&token, "expires_at"),
            missing_scopes: short.then(|| "api".to_owned()).into_iter().collect(),
            scopes,
        })
    }

    async fn username(&self) -> Result<String> {
        self.me().await.map(ToOwned::to_owned)
    }

    async fn renew_token(&self, expires_on: &str) -> Result<NewToken> {
        // Without the date the new one would last a week.
        let body = json!({ "expires_at": expires_on });
        let path = "api/v4/personal_access_tokens/self/rotate";
        let made = self.http.post(path, &body).await?;
        let token = made["token"].as_str().ok_or_else(unexpected)?;
        Ok(NewToken {
            token: Secret::new(token),
            expires_on: some_text(&made, "expires_at"),
        })
    }

    async fn pulls(&self, filter: &PullFilter) -> Result<PullPage> {
        let project = filter.project.as_deref().filter(|p| !p.is_empty());
        match (filter.role, project) {
            (PullRole::Any, None) => self.everything(filter).await,
            (PullRole::Any, Some(project)) => self.page(filter, &Owner::Project(project)).await,
            (role, project) => {
                let field = match role {
                    PullRole::Reviewer => "reviewRequestedMergeRequests",
                    PullRole::Assignee => "assignedMergeRequests",
                    PullRole::Author | PullRole::Any => "authoredMergeRequests",
                };
                self.page(filter, &Owner::Me(field, project)).await
            }
        }
    }

    async fn my_pulls(&self, role: PullRole) -> Result<Vec<PullSummary>> {
        let me = self.me().await?;
        let reviewer = role == PullRole::Reviewer;
        let found = if reviewer {
            self.collect("reviewRequestedMergeRequests").await?
        } else {
            let (mut mine, assigned) = futures::try_join!(
                self.collect("authoredMergeRequests"),
                self.collect("assignedMergeRequests"),
            )?;
            for pull in assigned {
                if !mine.iter().any(|p| p.reference == pull.reference) {
                    mine.push(pull);
                }
            }
            mine
        };
        stream::iter(found)
            .map(|mut pull| async move {
                if reviewer {
                    pull.outdated_review = self.is_outdated(&pull, me).await?;
                } else {
                    pull.waiting_reply = self.is_waiting_reply(&pull, me).await?;
                }
                Ok(pull)
            })
            .buffered(PARALLEL)
            .try_collect()
            .await
    }

    async fn mentions(&self) -> Result<Vec<ForgeMention>> {
        let query = [("state", "pending"), ("per_page", "100")];
        let answer = self.rest("todos", &query).await?;
        let todos = answer.as_array().ok_or_else(unexpected)?;
        Ok(todos
            .iter()
            .filter(|v| match v["action_name"].as_str() {
                Some("mentioned" | "directly_addressed") => true,
                Some("assigned") => v["target_type"] != "MergeRequest",
                _ => false,
            })
            .map(|v| ForgeMention {
                id: id(&v["id"]),
                target: match v["target_type"].as_str() {
                    Some("MergeRequest") => MentionTarget::Pull,
                    Some("Issue" | "WorkItem") => MentionTarget::Issue,
                    _ => MentionTarget::Other,
                },
                project: text(&v["project"], "path_with_namespace"),
                number: v["target"]["iid"].as_u64(),
                title: text(&v["target"], "title"),
                url: text(v, "target_url"),
                author: self.user(&v["author"]),
                created_at: time(v, "created_at").unwrap_or_default(),
            })
            .collect())
    }

    async fn pull(&self, pull: &PullRef) -> Result<PullDetail> {
        let place = place(pull);
        let (approvals_path, reviewers_path) =
            (format!("{place}/approvals"), format!("{place}/reviewers"));
        let project_path = format!("projects/{}", segment(&pull.project));
        let (v, approvals, reviewers, project, me) = futures::try_join!(
            self.rest(&place, &[]),
            self.optional(&approvals_path),
            self.optional(&reviewers_path),
            self.optional(&project_path),
            self.me(),
        )?;
        let approvals = approvals.unwrap_or_default();
        let mut summary = self.rest_pull(&v, me);
        if let Some(Value::Array(reviewers)) = reviewers {
            summary.reviewers = reviewers
                .iter()
                .map(|r| Reviewer {
                    user: self.user(&r["user"]),
                    state: review_state(r["state"].as_str().unwrap_or_default()),
                })
                .collect();
            summary.my_review = my_review(&summary.reviewers, me);
        }
        let (required, left) = (
            count(&approvals, "approvals_required"),
            count(&approvals, "approvals_left"),
        );
        let approved_by: Vec<_> = list(&approvals, "approved_by")
            .map(|a| self.user(&a["user"]))
            .collect();
        summary.approved = flag(&approvals, "approved");
        let blockers = blockers(&v, required, left);
        summary.mergeable = blockers.is_empty();
        let pipeline = &v["head_pipeline"];
        Ok(PullDetail {
            body: text(&v, "description"),
            assignees: list(&v, "assignees").map(|a| self.user(a)).collect(),
            i_approved: flag(&approvals, "user_has_approved"),
            can_approve: flag(&approvals, "user_can_approve"),
            can_merge: flag(&v["user"], "can_merge"),
            password_to_approve: flag(&approvals, "require_password_to_approve"),
            approved_by,
            approvals_required: required,
            approvals_left: left,
            blockers,
            pipeline: pipeline.is_object().then(|| PipelineRef {
                project: id(&pipeline["project_id"]),
                id: id(&pipeline["id"]),
            }),
            squash_rule: match project.unwrap_or_default()["squash_option"].as_str() {
                Some("always") => SquashRule::Always,
                Some("never") => SquashRule::Never,
                _ => SquashRule::Optional,
            },
            squash: flag(&v, "squash") || flag(&v, "squash_on_merge"),
            remove_branch: flag(&v, "force_remove_source_branch")
                || flag(&v, "should_remove_source_branch"),
            auto_merge: flag(&v, "merge_when_pipeline_succeeds"),
            // Big ones come as "1000+".
            changed_files: v["changes_count"]
                .as_str()
                .and_then(|n| n.trim_end_matches('+').parse().ok()),
            summary,
        })
    }

    async fn threads(&self, pull: &PullRef) -> Result<Vec<PullThread>> {
        self.discussions(&place(pull)).await
    }

    async fn diff(&self, pull: &PullRef) -> Result<PullDiff> {
        let place = place(pull);
        // First: if commits arrive in between, the comments go to a commit that has the lines or are refused.
        let v = self.rest(&place, &[]).await?;
        let refs = &v["diff_refs"];
        let path = format!("api/v4/{place}/diffs");
        let pages = self
            .http
            .get_pages(&path, &[("per_page", "100")], REST_PAGES);
        let (found, truncated) = match pages.await {
            Ok(pages) => (pages.items, pages.more),
            // Before 15.7.
            Err(e) if e.code == ErrorCode::NotFound => {
                let mut old = self.rest(&format!("{place}/changes"), &[]).await?;
                let more = flag(&old, "overflow");
                match old["changes"].take() {
                    Value::Array(files) => (files, more),
                    _ => return Err(unexpected()),
                }
            }
            Err(e) => return Err(e),
        };
        Ok(PullDiff {
            files: found.iter().map(file).collect(),
            base_sha: text(refs, "base_sha"),
            start_sha: text(refs, "start_sha"),
            head_sha: text(refs, "head_sha"),
            truncated,
        })
    }

    async fn pipeline(&self, pipeline: &PipelineRef) -> Result<Pipeline> {
        let place = format!(
            "projects/{}/pipelines/{}",
            segment(&pipeline.project),
            segment(&pipeline.id)
        );
        let (jobs_path, bridges_path) = (format!("{place}/jobs"), format!("{place}/bridges"));
        let (v, mut jobs, bridges) = futures::try_join!(
            self.rest(&place, &[]),
            self.all(&jobs_path),
            self.optional(&bridges_path),
        )?;
        if let Some(Value::Array(bridges)) = bridges {
            jobs.extend(bridges);
        }
        Ok(Pipeline {
            reference: pipeline.clone(),
            state: v["status"].as_str().map(run_state).unwrap_or_default(),
            branch: text(&v, "ref"),
            sha: text(&v, "sha"),
            url: text(&v, "web_url"),
            created_at: time(&v, "created_at").unwrap_or_default(),
            duration_secs: v["duration"].as_f64(),
            stages: stages(jobs, &pipeline.project),
        })
    }

    async fn job_log(&self, project: &str, job: &str) -> Result<JobLog> {
        let path = format!(
            "api/v4/projects/{}/jobs/{}/trace",
            segment(project),
            segment(job)
        );
        let answer = self.http.download(&path, &[], MAX_LOG).await?;
        let (text, truncated) = job_log(&String::from_utf8_lossy(&answer.body));
        Ok(JobLog { text, truncated })
    }

    async fn act(
        &self,
        pull: &PullRef,
        action: &PullAction,
        password: Option<&Secret>,
    ) -> Result<()> {
        match self.apply(pull, action, password).await {
            Ok(()) => Ok(()),
            Err(e) => Err(self.refused(e).await),
        }
    }

    async fn run_job(&self, project: &str, job: &str, action: JobAction) -> Result<()> {
        let verb = match action {
            JobAction::Retry => "retry",
            JobAction::Start => "play",
            JobAction::Cancel => "cancel",
        };
        let path = format!(
            "api/v4/projects/{}/jobs/{}/{verb}",
            segment(project),
            segment(job)
        );
        match self.http.post(&path, &json!({})).await {
            Ok(_) => Ok(()),
            Err(e) => Err(self.refused(e).await),
        }
    }
}

#[cfg(test)]
#[path = "gitlab_tests.rs"]
mod tests;

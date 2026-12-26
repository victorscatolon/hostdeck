//! Git services (GitLab, GitHub, Gitea): saved accounts and the format every service answers in.
//! "Pull" is a pull request or a merge request. Times are in milliseconds since 1970.
use crate::Error;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum ForgeKind {
    #[default]
    Gitlab,
    Github,
    /// Also Forgejo, which keeps the same API.
    Gitea,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct ForgeAccount {
    pub id: String,
    pub name: String,
    pub kind: ForgeKind,
    /// Address of the site, not of its API.
    pub url: String,
    /// SSH host the requests go through.
    pub host_id: Option<String>,
    pub secret_id: Option<String>,
    pub ca_cert_path: Option<String>,
    /// The user accepted sending the token over plain HTTP.
    pub allow_plain_http: bool,
    pub color: Option<String>,
    /// Last day of the token (`YYYY-MM-DD`), when the service tells or the user fills it in.
    pub token_expires_on: Option<String>,
    pub notify_reviews: bool,
    pub notify_pipelines: bool,
    pub notify_comments: bool,
}

impl Default for ForgeAccount {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            kind: ForgeKind::default(),
            url: String::new(),
            host_id: None,
            secret_id: None,
            ca_cert_path: None,
            allow_plain_http: false,
            color: None,
            token_expires_on: None,
            notify_reviews: true,
            notify_pipelines: true,
            notify_comments: true,
        }
    }
}

/// What the account is able to do now. Only `Refused` leads to creating a new token.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum ForgeHealth {
    Ok,
    /// No answer: no network, VPN off, or the server is down.
    Offline,
    /// The token is wrong, expired or was revoked.
    Refused,
    /// The token is valid but not allowed here.
    Denied,
    Limited,
    /// Any other failure, such as a wrong address or certificate path.
    Failed,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct ForgeCapabilities {
    pub request_changes: bool,
    pub auto_merge: bool,
    pub resolve_threads: bool,
    pub manual_jobs: bool,
    /// One job can be canceled without stopping the others.
    pub cancel_jobs: bool,
    /// The token can be replaced through the API.
    pub rotate_token: bool,
    /// A new pull already tells whether its branch goes away after the merge.
    pub remove_branch_on_create: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct ForgeUser {
    pub username: String,
    pub name: String,
    /// Only when it is in the server of the account: another one would learn who uses it.
    pub avatar_url: Option<String>,
}

/// Answer of the "Test" button.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct ForgeTest {
    pub user: ForgeUser,
    pub version: Option<String>,
    pub token_expires_on: Option<String>,
    /// Empty when the service does not tell.
    pub scopes: Vec<String>,
    /// Scopes to add for everything to work.
    pub missing_scopes: Vec<String>,
}

/// `project` is the full path, such as `group/app`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct PullRef {
    pub project: String,
    #[ts(type = "number")]
    pub number: u64,
}

/// `project` may not be the one of the pull: with a fork, the pipeline runs there. Path or id.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct PipelineRef {
    pub project: String,
    pub id: String,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum RunState {
    #[default]
    Pending,
    Running,
    Success,
    Failed,
    Canceled,
    Skipped,
    /// Waiting for someone to start it.
    Manual,
}

impl RunState {
    /// Nothing changes until someone acts.
    pub fn is_settled(self) -> bool {
        !matches!(self, Self::Pending | Self::Running)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum PullState {
    #[default]
    Open,
    Closed,
    Merged,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum ReviewState {
    #[default]
    Pending,
    Commented,
    Approved,
    ChangesRequested,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct Reviewer {
    pub user: ForgeUser,
    pub state: ReviewState,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct ForgeLabel {
    pub name: String,
    /// `#rrggbb`.
    pub color: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct PullSummary {
    pub reference: PullRef,
    pub title: String,
    pub url: String,
    pub state: PullState,
    pub draft: bool,
    pub author: ForgeUser,
    #[ts(type = "number")]
    pub created_at: i64,
    #[ts(type = "number")]
    pub updated_at: i64,
    pub source_branch: String,
    pub target_branch: String,
    /// Sent back when approving and merging, so that only what was on the screen is accepted.
    pub head_sha: String,
    pub labels: Vec<ForgeLabel>,
    pub reviewers: Vec<Reviewer>,
    /// `None`: there is no pipeline, or this list does not tell.
    pub pipeline: Option<RunState>,
    pub conflicts: bool,
    pub approved: bool,
    /// The service would accept the merge now.
    pub mergeable: bool,
    pub comments: u32,
    pub open_threads: u32,
    /// `None` when the user of the account is not a reviewer.
    pub my_review: Option<ReviewState>,
    /// Commits arrived after the review of the user of the account.
    pub outdated_review: bool,
    /// The last message of an open thread is from someone else.
    pub waiting_reply: bool,
}

/// Relation of the user of the account with the pull.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum PullRole {
    #[default]
    Author,
    Reviewer,
    Assignee,
    Any,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct PullFilter {
    pub role: PullRole,
    pub state: PullState,
    pub project: Option<String>,
    pub text: String,
    /// `PullPage::next` of the previous page.
    pub cursor: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct PullPage {
    pub items: Vec<PullSummary>,
    pub next: Option<String>,
}

/// Whether the commits are joined into one, by a rule of the project.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum SquashRule {
    #[default]
    Optional,
    Always,
    Never,
}

/// Why it cannot be merged yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum MergeBlocker {
    Draft,
    Conflicts,
    PipelineRunning,
    PipelineFailed,
    Approvals,
    ChangesRequested,
    OpenThreads,
    NeedsRebase,
    NotOpen,
    /// The service is still working it out.
    Checking,
    /// A rule of the service without an equivalent here.
    Other,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct PullDetail {
    pub summary: PullSummary,
    /// Markdown written by third parties.
    pub body: String,
    pub assignees: Vec<ForgeUser>,
    pub approved_by: Vec<ForgeUser>,
    pub approvals_required: u32,
    pub approvals_left: u32,
    pub i_approved: bool,
    pub can_approve: bool,
    pub can_merge: bool,
    /// The project asks for the password of the user on each approval.
    pub password_to_approve: bool,
    pub blockers: Vec<MergeBlocker>,
    pub pipeline: Option<PipelineRef>,
    pub squash: bool,
    pub squash_rule: SquashRule,
    pub remove_branch: bool,
    pub auto_merge: bool,
    pub changed_files: Option<u32>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct PullComment {
    pub id: String,
    pub author: ForgeUser,
    /// Markdown written by third parties.
    pub body: String,
    #[ts(type = "number")]
    pub created_at: i64,
    pub edited: bool,
    /// Written by the service: "added 2 commits".
    pub system: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct ThreadPlace {
    pub path: String,
    pub old_line: Option<u32>,
    pub new_line: Option<u32>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct PullThread {
    pub id: String,
    pub resolvable: bool,
    pub resolved: bool,
    /// It takes answers in place.
    pub can_reply: bool,
    /// Where in the changes; `None` in the general conversation.
    pub place: Option<ThreadPlace>,
    pub comments: Vec<PullComment>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct PipelineJob {
    pub id: String,
    pub name: String,
    pub state: RunState,
    pub allow_failure: bool,
    pub url: String,
    #[ts(type = "number | null")]
    pub started_at: Option<i64>,
    pub duration_secs: Option<f64>,
    /// Set when the job is only the start of another pipeline, and so has no log.
    pub child: Option<PipelineRef>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct PipelineStage {
    pub name: String,
    pub state: RunState,
    pub jobs: Vec<PipelineJob>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct Pipeline {
    pub reference: PipelineRef,
    pub state: RunState,
    pub branch: String,
    pub sha: String,
    pub url: String,
    #[ts(type = "number")]
    pub created_at: i64,
    pub duration_secs: Option<f64>,
    pub stages: Vec<PipelineStage>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum FileChange {
    #[default]
    Modified,
    Added,
    Removed,
    Renamed,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct PullFile {
    pub path: String,
    /// The same as `path` unless it was renamed.
    pub old_path: String,
    pub change: FileChange,
    pub additions: u32,
    pub deletions: u32,
    /// Unified, without the names of the files. `None`: not text, or too big for the service to send.
    pub patch: Option<String>,
}

/// The changes of a pull, and the commits they are between.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct PullDiff {
    pub files: Vec<PullFile>,
    pub base_sha: String,
    /// The same as `base_sha` where the service does not tell them apart.
    pub start_sha: String,
    pub head_sha: String,
    /// There are more files.
    pub truncated: bool,
}

/// What the user does to a pull. The commit is the one that was on the screen: with another one there,
/// the service must refuse.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
#[ts(export)]
pub enum PullAction {
    Comment {
        body: String,
    },
    /// Starts a conversation in the changes. The commits and the paths come from the `PullDiff`.
    CommentLine {
        body: String,
        path: String,
        old_path: String,
        /// Both in a line that did not change.
        old_line: Option<u32>,
        new_line: Option<u32>,
        base_sha: String,
        start_sha: String,
        head_sha: String,
    },
    Reply {
        thread: String,
        body: String,
    },
    Resolve {
        thread: String,
        resolved: bool,
    },
    Approve {
        head_sha: String,
    },
    Unapprove,
    /// `body` says what has to change.
    RequestChanges {
        body: String,
    },
    Merge {
        head_sha: String,
        squash: bool,
        remove_branch: bool,
        /// Merges by itself once everything the project asks for is there, instead of now.
        when_ready: bool,
    },
    CancelAutoMerge,
    SetOpen {
        open: bool,
    },
    SetDraft {
        draft: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum JobAction {
    Retry,
    /// For a manual job.
    Start,
    Cancel,
}

/// End of the log, as plain text.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct JobLog {
    pub text: String,
    /// The beginning was left out.
    pub truncated: bool,
}

/// Groups of the first page, in order of precedence.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum AttentionGroup {
    Review,
    Problem,
    Reply,
    Ready,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct AttentionItem {
    pub group: AttentionGroup,
    pub pull: PullSummary,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum MentionTarget {
    Pull,
    Issue,
    #[default]
    Other,
}

/// Something addressed to the user: a mention or an assigned issue.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct ForgeMention {
    pub id: String,
    pub target: MentionTarget,
    pub project: String,
    #[ts(type = "number | null")]
    pub number: Option<u64>,
    pub title: String,
    pub url: String,
    pub author: ForgeUser,
    #[ts(type = "number")]
    pub created_at: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct ForgeInbox {
    /// Username of the account.
    pub me: String,
    pub items: Vec<AttentionItem>,
    /// Every open pull of the user, also those that need nothing now.
    pub mine: Vec<PullSummary>,
    pub mentions: Vec<ForgeMention>,
    /// Why the mentions are missing, when only they failed.
    pub mentions_error: Option<Error>,
}

/// A project the user follows, or takes part in.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct ForgeProject {
    /// Full path, such as `group/app`.
    pub path: String,
    pub name: String,
    pub url: String,
    /// Empty in a project without commits.
    pub default_branch: String,
    pub starred: bool,
    #[ts(type = "number")]
    pub updated_at: i64,
}

/// What is needed to open a pull or an issue in a project.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct ProjectDetail {
    pub project: ForgeProject,
    /// Text the description of a new pull starts with.
    pub template: String,
    pub labels: Vec<ForgeLabel>,
    /// The project removes the branch after the merge.
    pub remove_branch: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct ForgeBranch {
    pub name: String,
    pub url: String,
    /// Of the last commit.
    #[ts(type = "number")]
    pub updated_at: i64,
    pub author: String,
    /// The last commit is from the user of the account.
    pub mine: bool,
    /// There is an open pull from it.
    pub has_pull: bool,
}

/// Someone who can be chosen. The service only takes the `id`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct ForgePerson {
    pub id: String,
    pub user: ForgeUser,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct PipelineSummary {
    pub reference: PipelineRef,
    pub state: RunState,
    pub title: String,
    pub branch: String,
    pub sha: String,
    pub url: String,
    #[ts(type = "number")]
    pub created_at: i64,
}

/// Both branches are of the same project.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct NewPull {
    pub project: String,
    pub source_branch: String,
    pub target_branch: String,
    pub title: String,
    pub body: String,
    /// `ForgePerson::id`.
    pub reviewers: Vec<String>,
    pub draft: bool,
    /// Only where `ForgeCapabilities::remove_branch_on_create`.
    pub remove_branch: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct CreatedPull {
    pub reference: PullRef,
    /// It was created, but without some of the reviewers.
    pub reviewers_missing: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct IssueRef {
    pub project: String,
    #[ts(type = "number")]
    pub number: u64,
}

/// Relation of the user of the account with the issue.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum IssueRole {
    #[default]
    Assignee,
    Author,
    /// Asks for a project.
    Any,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct IssueFilter {
    pub role: IssueRole,
    pub closed: bool,
    pub project: Option<String>,
    pub text: String,
    /// `IssuePage::next` of the previous page.
    pub cursor: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct IssueSummary {
    pub reference: IssueRef,
    pub title: String,
    pub url: String,
    pub closed: bool,
    pub author: ForgeUser,
    pub assignees: Vec<ForgePerson>,
    pub labels: Vec<ForgeLabel>,
    pub comments: u32,
    #[ts(type = "number")]
    pub created_at: i64,
    #[ts(type = "number")]
    pub updated_at: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct IssuePage {
    pub items: Vec<IssueSummary>,
    pub next: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct IssueDetail {
    pub summary: IssueSummary,
    /// Markdown written by third parties.
    pub body: String,
}

/// Labels and people are added and removed, not replaced: someone may have changed the others.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
#[ts(export)]
pub enum IssueAction {
    Comment {
        body: String,
    },
    Reply {
        thread: String,
        body: String,
    },
    SetOpen {
        open: bool,
    },
    Labels {
        add: Vec<String>,
        remove: Vec<String>,
    },
    /// `ForgePerson::id`.
    Assignees {
        add: Vec<String>,
        remove: Vec<String>,
    },
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct NewIssue {
    pub project: String,
    pub title: String,
    pub body: String,
    pub labels: Vec<String>,
    /// `ForgePerson::id`.
    pub assignees: Vec<String>,
}

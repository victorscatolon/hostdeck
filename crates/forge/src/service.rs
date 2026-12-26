use crate::attention::group;
use crate::services::github::Github;
use crate::services::gitlab::Gitlab;
use async_trait::async_trait;
use hostdeck_core::forge::*;
use hostdeck_core::ssh::SshChannels;
use hostdeck_core::{Error, ErrorCode, Result, Secret};
use std::collections::HashSet;
use std::sync::Arc;

/// A saved account with its token in hand.
#[derive(Clone)]
pub struct AccountConfig {
    pub account: ForgeAccount,
    pub token: Option<Secret>,
    /// Present when the requests go through an SSH host.
    pub channels: Option<Arc<dyn SshChannels>>,
}

/// Projects and issues. As in `Forge`, after a `Timeout` or `Network` it is not known whether a change
/// was done.
#[async_trait]
pub trait ForgeWork: Send + Sync {
    /// The ones the user starred and the ones they take part in, most recent first.
    async fn projects(&self, text: &str) -> Result<Vec<ForgeProject>>;

    async fn project(&self, project: &str) -> Result<ProjectDetail>;

    /// Most recent first. In a big project not all of them come: `text` looks for the others.
    async fn branches(&self, project: &str, text: &str) -> Result<Vec<ForgeBranch>>;

    /// Who can review, or be responsible for something, in the project.
    async fn people(&self, project: &str, text: &str) -> Result<Vec<ForgePerson>>;

    /// The last ones.
    async fn pipelines(&self, project: &str) -> Result<Vec<PipelineSummary>>;

    async fn create_pull(&self, pull: &NewPull) -> Result<CreatedPull>;

    async fn issues(&self, filter: &IssueFilter) -> Result<IssuePage>;

    async fn issue(&self, issue: &IssueRef) -> Result<IssueDetail>;

    async fn issue_threads(&self, issue: &IssueRef) -> Result<Vec<PullThread>>;

    async fn act_on_issue(&self, issue: &IssueRef, action: &IssueAction) -> Result<()>;

    async fn create_issue(&self, issue: &NewIssue) -> Result<IssueRef>;
}

/// A token that replaced another one, already revoked by then.
pub struct NewToken {
    pub token: Secret,
    /// `YYYY-MM-DD`.
    pub expires_on: Option<String>,
}

/// What a service does. Dropping a future cancels the request.
#[async_trait]
pub trait Forge: ForgeWork {
    /// Checks the address and the token.
    async fn test(&self) -> Result<ForgeTest>;

    async fn username(&self) -> Result<String>;

    /// Replaces the token by one valid until `expires_on` (`YYYY-MM-DD`). The old one stops working at
    /// once: never drop this future, and never call it with a token that was refused.
    async fn renew_token(&self, _expires_on: &str) -> Result<NewToken> {
        Err(Error::new(
            ErrorCode::Unsupported,
            "this service cannot replace a token",
        ))
    }

    async fn pulls(&self, filter: &PullFilter) -> Result<PullPage>;

    /// Open pulls the user wrote, is responsible for (`Author`) or has to review (`Reviewer`), with
    /// `outdated_review` and `waiting_reply` worked out. The other roles are never asked for.
    async fn my_pulls(&self, role: PullRole) -> Result<Vec<PullSummary>>;

    async fn mentions(&self) -> Result<Vec<ForgeMention>>;

    async fn pull(&self, pull: &PullRef) -> Result<PullDetail>;

    async fn threads(&self, pull: &PullRef) -> Result<Vec<PullThread>>;

    async fn diff(&self, pull: &PullRef) -> Result<PullDiff>;

    async fn pipeline(&self, pipeline: &PipelineRef) -> Result<Pipeline>;

    async fn job_log(&self, project: &str, job: &str) -> Result<JobLog>;

    /// `password` is for projects that ask for it on each approval. After a `Timeout` or `Network` it
    /// is not known whether it was done: read the pull again before repeating.
    async fn act(
        &self,
        pull: &PullRef,
        action: &PullAction,
        password: Option<&Secret>,
    ) -> Result<()>;

    async fn run_job(&self, project: &str, job: &str, action: JobAction) -> Result<()>;

    async fn inbox(&self) -> Result<ForgeInbox> {
        let (me, review, mine, mentions) = futures::try_join!(
            self.username(),
            self.my_pulls(PullRole::Reviewer),
            self.my_pulls(PullRole::Author),
            async { Ok(self.mentions().await) },
        )?;
        let (mentions, mentions_error) = match mentions {
            Ok(mentions) => (mentions, None),
            // These are about the whole account, not about the mentions.
            Err(e) if matches!(health(&e), ForgeHealth::Offline | ForgeHealth::Refused) => {
                return Err(e);
            }
            Err(e) => (Vec::new(), Some(e)),
        };
        let mut seen = HashSet::new();
        let mut items = Vec::new();
        for (role, pulls) in [(PullRole::Reviewer, &review), (PullRole::Author, &mine)] {
            for pull in pulls {
                if let Some(group) = group(role, pull)
                    && seen.insert(pull.reference.clone())
                {
                    items.push(AttentionItem {
                        group,
                        pull: pull.clone(),
                    });
                }
            }
        }
        Ok(ForgeInbox {
            me,
            items,
            mine,
            mentions,
            mentions_error,
        })
    }
}

pub fn connect(config: AccountConfig) -> Result<Arc<dyn Forge>> {
    match config.account.kind {
        ForgeKind::Gitlab => Ok(Arc::new(Gitlab::new(config)?)),
        ForgeKind::Github => Ok(Arc::new(Github::new(config)?)),
        ForgeKind::Gitea => Err(Error::new(
            ErrorCode::Unsupported,
            "this service is not available yet",
        )),
    }
}

pub fn capabilities(kind: ForgeKind) -> ForgeCapabilities {
    match kind {
        ForgeKind::Gitlab => ForgeCapabilities {
            request_changes: true,
            auto_merge: true,
            resolve_threads: true,
            manual_jobs: true,
            cancel_jobs: true,
            rotate_token: true,
            remove_branch_on_create: true,
        },
        ForgeKind::Github => ForgeCapabilities {
            request_changes: true,
            auto_merge: true,
            resolve_threads: true,
            ..ForgeCapabilities::default()
        },
        ForgeKind::Gitea => ForgeCapabilities {
            request_changes: true,
            auto_merge: true,
            ..ForgeCapabilities::default()
        },
    }
}

/// State of a group of jobs. One that may fail does not count.
pub(crate) fn stage_state(jobs: &[PipelineJob]) -> RunState {
    use RunState::*;
    let has = |state| jobs.iter().any(|j| j.state == state && !j.allow_failure);
    let every = |state| jobs.iter().all(|j| j.state == state);
    if jobs.iter().any(|j| j.state == Running) {
        Running
    } else if has(Failed) {
        Failed
    } else if has(Canceled) {
        Canceled
    } else if has(Pending) {
        Pending
    } else if every(Manual) || has(Manual) {
        Manual
    } else if every(Skipped) {
        Skipped
    } else {
        Success
    }
}

/// What a failure says about the account.
pub fn health(error: &Error) -> ForgeHealth {
    match error.code {
        ErrorCode::Network | ErrorCode::Timeout => ForgeHealth::Offline,
        ErrorCode::AuthFailed => ForgeHealth::Refused,
        ErrorCode::PermissionDenied => ForgeHealth::Denied,
        ErrorCode::RateLimited => ForgeHealth::Limited,
        _ => ForgeHealth::Failed,
    }
}

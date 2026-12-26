use super::App;
use super::observe::cancellable;
use crate::forge::SavedToken;
use hostdeck_core::forge::*;
use hostdeck_core::{Result, Secret};
use hostdeck_forge::{capabilities, renew};

#[tauri::command]
pub fn forge_capabilities(kind: ForgeKind) -> ForgeCapabilities {
    capabilities(kind)
}

/// `account` may not have been saved yet; `token` replaces the saved one.
#[tauri::command]
pub async fn forge_test(
    app: App<'_>,
    account: ForgeAccount,
    token: Option<Secret>,
    op_id: String,
) -> Result<ForgeTest> {
    cancellable(&app, &op_id, async |cancel| {
        app.forges.open_host(&account, &cancel).await?;
        app.forges.build(account, token).await?.test().await
    })
    .await
}

/// Without `connect`, of the automatic refresh, neither this nor the next ones open an SSH connection.
#[tauri::command]
pub async fn forge_inbox(
    app: App<'_>,
    account_id: String,
    connect: bool,
    op_id: String,
) -> Result<ForgeInbox> {
    cancellable(&app, &op_id, async |cancel| {
        let account = app.forges.account(&account_id, connect, &cancel).await?;
        account.inbox().await
    })
    .await
}

#[tauri::command]
pub async fn forge_pulls(
    app: App<'_>,
    account_id: String,
    filter: PullFilter,
    connect: bool,
    op_id: String,
) -> Result<PullPage> {
    cancellable(&app, &op_id, async |cancel| {
        let account = app.forges.account(&account_id, connect, &cancel).await?;
        account.pulls(&filter).await
    })
    .await
}

#[tauri::command]
pub async fn forge_pull(
    app: App<'_>,
    account_id: String,
    pull: PullRef,
    connect: bool,
    op_id: String,
) -> Result<PullDetail> {
    cancellable(&app, &op_id, async |cancel| {
        let account = app.forges.account(&account_id, connect, &cancel).await?;
        account.pull(&pull).await
    })
    .await
}

#[tauri::command]
pub async fn forge_threads(
    app: App<'_>,
    account_id: String,
    pull: PullRef,
    connect: bool,
    op_id: String,
) -> Result<Vec<PullThread>> {
    cancellable(&app, &op_id, async |cancel| {
        let account = app.forges.account(&account_id, connect, &cancel).await?;
        account.threads(&pull).await
    })
    .await
}

#[tauri::command]
pub async fn forge_diff(
    app: App<'_>,
    account_id: String,
    pull: PullRef,
    connect: bool,
    op_id: String,
) -> Result<PullDiff> {
    cancellable(&app, &op_id, async |cancel| {
        let account = app.forges.account(&account_id, connect, &cancel).await?;
        account.diff(&pull).await
    })
    .await
}

#[tauri::command]
pub async fn forge_pipeline(
    app: App<'_>,
    account_id: String,
    pipeline: PipelineRef,
    connect: bool,
    op_id: String,
) -> Result<Pipeline> {
    cancellable(&app, &op_id, async |cancel| {
        let account = app.forges.account(&account_id, connect, &cancel).await?;
        account.pipeline(&pipeline).await
    })
    .await
}

/// `project` is the one of the pipeline.
#[tauri::command]
pub async fn forge_job_log(
    app: App<'_>,
    account_id: String,
    project: String,
    job: String,
    connect: bool,
    op_id: String,
) -> Result<JobLog> {
    cancellable(&app, &op_id, async |cancel| {
        let account = app.forges.account(&account_id, connect, &cancel).await?;
        account.job_log(&project, &job).await
    })
    .await
}

/// `password` is only for a project that asks for it on each approval, and is not kept.
#[tauri::command]
pub async fn forge_act(
    app: App<'_>,
    account_id: String,
    pull: PullRef,
    action: PullAction,
    password: Option<Secret>,
    op_id: String,
) -> Result<()> {
    cancellable(&app, &op_id, async |cancel| {
        let account = app.forges.account(&account_id, true, &cancel).await?;
        account.act(&pull, &action, password.as_ref()).await
    })
    .await
}

/// `project` is the one of the pipeline.
#[tauri::command]
pub async fn forge_run_job(
    app: App<'_>,
    account_id: String,
    project: String,
    job: String,
    action: JobAction,
    op_id: String,
) -> Result<()> {
    cancellable(&app, &op_id, async |cancel| {
        let account = app.forges.account(&account_id, true, &cancel).await?;
        account.run_job(&project, &job, action).await
    })
    .await
}

#[tauri::command]
pub async fn forge_projects(
    app: App<'_>,
    account_id: String,
    text: String,
    connect: bool,
    op_id: String,
) -> Result<Vec<ForgeProject>> {
    cancellable(&app, &op_id, async |cancel| {
        let account = app.forges.account(&account_id, connect, &cancel).await?;
        account.projects(&text).await
    })
    .await
}

#[tauri::command]
pub async fn forge_project(
    app: App<'_>,
    account_id: String,
    project: String,
    connect: bool,
    op_id: String,
) -> Result<ProjectDetail> {
    cancellable(&app, &op_id, async |cancel| {
        let account = app.forges.account(&account_id, connect, &cancel).await?;
        account.project(&project).await
    })
    .await
}

#[tauri::command]
pub async fn forge_branches(
    app: App<'_>,
    account_id: String,
    project: String,
    text: String,
    connect: bool,
    op_id: String,
) -> Result<Vec<ForgeBranch>> {
    cancellable(&app, &op_id, async |cancel| {
        let account = app.forges.account(&account_id, connect, &cancel).await?;
        account.branches(&project, &text).await
    })
    .await
}

#[tauri::command]
pub async fn forge_people(
    app: App<'_>,
    account_id: String,
    project: String,
    text: String,
    connect: bool,
    op_id: String,
) -> Result<Vec<ForgePerson>> {
    cancellable(&app, &op_id, async |cancel| {
        let account = app.forges.account(&account_id, connect, &cancel).await?;
        account.people(&project, &text).await
    })
    .await
}

#[tauri::command]
pub async fn forge_pipelines(
    app: App<'_>,
    account_id: String,
    project: String,
    connect: bool,
    op_id: String,
) -> Result<Vec<PipelineSummary>> {
    cancellable(&app, &op_id, async |cancel| {
        let account = app.forges.account(&account_id, connect, &cancel).await?;
        account.pipelines(&project).await
    })
    .await
}

#[tauri::command]
pub async fn forge_create_pull(
    app: App<'_>,
    account_id: String,
    pull: NewPull,
    op_id: String,
) -> Result<CreatedPull> {
    cancellable(&app, &op_id, async |cancel| {
        let account = app.forges.account(&account_id, true, &cancel).await?;
        account.create_pull(&pull).await
    })
    .await
}

#[tauri::command]
pub async fn forge_issues(
    app: App<'_>,
    account_id: String,
    filter: IssueFilter,
    connect: bool,
    op_id: String,
) -> Result<IssuePage> {
    cancellable(&app, &op_id, async |cancel| {
        let account = app.forges.account(&account_id, connect, &cancel).await?;
        account.issues(&filter).await
    })
    .await
}

#[tauri::command]
pub async fn forge_issue(
    app: App<'_>,
    account_id: String,
    issue: IssueRef,
    connect: bool,
    op_id: String,
) -> Result<IssueDetail> {
    cancellable(&app, &op_id, async |cancel| {
        let account = app.forges.account(&account_id, connect, &cancel).await?;
        account.issue(&issue).await
    })
    .await
}

#[tauri::command]
pub async fn forge_issue_threads(
    app: App<'_>,
    account_id: String,
    issue: IssueRef,
    connect: bool,
    op_id: String,
) -> Result<Vec<PullThread>> {
    cancellable(&app, &op_id, async |cancel| {
        let account = app.forges.account(&account_id, connect, &cancel).await?;
        account.issue_threads(&issue).await
    })
    .await
}

#[tauri::command]
pub async fn forge_act_on_issue(
    app: App<'_>,
    account_id: String,
    issue: IssueRef,
    action: IssueAction,
    op_id: String,
) -> Result<()> {
    cancellable(&app, &op_id, async |cancel| {
        let account = app.forges.account(&account_id, true, &cancel).await?;
        account.act_on_issue(&issue, &action).await
    })
    .await
}

#[tauri::command]
pub async fn forge_create_issue(
    app: App<'_>,
    account_id: String,
    issue: NewIssue,
    op_id: String,
) -> Result<IssueRef> {
    cancellable(&app, &op_id, async |cancel| {
        let account = app.forges.account(&account_id, true, &cancel).await?;
        account.create_issue(&issue).await
    })
    .await
}

/// Replaces the token of the account, and tells whether the sync has the new one. It cannot be
/// cancelled: the old token is revoked before the new one arrives.
#[tauri::command]
pub async fn forge_renew_token(
    app: App<'_>,
    account_id: String,
    expires_on: String,
) -> Result<bool> {
    let home = SavedToken {
        forges: &app.forges,
        sync: &app.sync,
        store: &app.store,
        account_id,
    };
    renew(&home, &expires_on).await
}

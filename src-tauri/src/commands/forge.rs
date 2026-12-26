use super::App;
use super::observe::cancellable;
use hostdeck_core::forge::*;
use hostdeck_core::{Result, Secret};
use hostdeck_forge::capabilities;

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

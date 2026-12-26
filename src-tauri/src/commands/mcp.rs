use super::App;
use portopus_core::Result;
use portopus_core::mcp::*;

#[tauri::command]
pub async fn mcp_status(app: App<'_>) -> Result<McpStatus> {
    app.require_unlocked()?;
    app.mcp.status().await
}

#[tauri::command]
pub async fn mcp_config_get(app: App<'_>) -> Result<McpConfig> {
    app.mcp.config().await
}

#[tauri::command]
pub async fn mcp_config_set(app: App<'_>, value: McpConfig) -> Result<()> {
    app.mcp.set_config(value).await
}

#[tauri::command]
pub async fn mcp_start(app: App<'_>) -> Result<()> {
    app.require_unlocked()?;
    app.mcp.start().await
}

#[tauri::command]
pub async fn mcp_stop(app: App<'_>) -> Result<()> {
    app.mcp.stop().await;
    Ok(())
}

/// Token of the HTTP address. `reset` makes another, and the old one stops working.
#[tauri::command]
pub async fn mcp_token(app: App<'_>, reset: bool) -> Result<String> {
    app.require_unlocked()?;
    if reset {
        return app.mcp.reset_token().await;
    }
    app.mcp.token().await
}

#[tauri::command]
pub async fn mcp_activity(app: App<'_>) -> Result<Vec<McpActivity>> {
    app.require_unlocked()?;
    Ok(app.mcp.activity())
}

#[tauri::command]
pub async fn mcp_activity_clear(app: App<'_>) -> Result<()> {
    app.mcp.clear_activity();
    Ok(())
}

#[tauri::command]
pub async fn mcp_answer(app: App<'_>, id: String, answer: McpAnswer) -> Result<()> {
    app.require_unlocked()?;
    app.mcp.answer(&id, answer);
    Ok(())
}

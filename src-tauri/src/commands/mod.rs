//! Commands called by the UI. The contract is in `src/ipc/commands.ts`.
mod api;
mod boards;
mod containers;
mod credentials;
mod db;
mod desktop;
mod device;
mod entities;
mod files;
mod forge;
mod import;
mod mcp;
mod notes;
mod observe;
mod ssh;
mod sync;
mod terminal;
mod vault;

#[cfg(mobile)]
use crate::mobile as notify;
#[cfg(desktop)]
use crate::notify;
use crate::state::AppState;
use portopus_core::db::JobProgress;
use portopus_core::{Error, ErrorCode, Result};
use tauri::ipc::{Channel, Invoke};
use tauri::{State, Wry};
use tokio::sync::mpsc;

#[cfg(mobile)]
pub use device::{LatestVersion, PickOptions};

pub type App<'a> = State<'a, AppState>;

#[tauri::command]
fn op_cancel(app: App<'_>, op_id: String) {
    app.cancel_op(&op_id);
}

#[tauri::command]
fn updates_enabled(app: App<'_>) -> bool {
    app.updates
}

/// Combination that brings the window to the front from any program. Empty turns it off.
#[tauri::command]
fn global_shortcut_set(handle: tauri::AppHandle, combo: String) -> Result<()> {
    #[cfg(desktop)]
    return crate::global_shortcut::set(&handle, &combo);
    #[cfg(mobile)]
    {
        let _ = (handle, combo);
        Err(unsupported())
    }
}

#[tauri::command]
fn notification_show(app: App<'_>, handle: tauri::AppHandle, notice: notify::Notice) -> Result<()> {
    app.require_unlocked()?;
    notify::show(&handle, notice);
    Ok(())
}

/// On Windows the updater ends the process without `RunEvent::Exit`, so the core closes before it.
/// The other systems replace the files and restart, which goes through the normal exit.
#[tauri::command]
async fn update_prepare(app: App<'_>) -> Result<bool> {
    if cfg!(windows) {
        app.shutdown_in_time().await;
    }
    Ok(cfg!(windows))
}

/// Restarts into the version just installed.
#[tauri::command]
fn update_restart(handle: tauri::AppHandle) {
    #[cfg(desktop)]
    crate::relaunch::restart(&handle);
    #[cfg(mobile)]
    handle.restart();
}

fn unsupported() -> Error {
    Error::new(
        ErrorCode::Unsupported,
        "this is not available on this system",
    )
}

/// Carries the progress of a core task to the UI's channel.
fn progress(channel: Channel<JobProgress>) -> mpsc::Sender<JobProgress> {
    let (tx, mut rx) = mpsc::channel(8);
    tauri::async_runtime::spawn(async move {
        while let Some(p) = rx.recv().await {
            if channel.send(p).is_err() {
                return;
            }
        }
    });
    tx
}

/// Blocking work (system dialogs, processes) outside the async threads.
async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T> + Send + 'static) -> Result<T> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| Error::internal(format!("task failed: {e}")))?
}

/// The other windows show pages from outside: see `api_preview`.
fn guarded<T>(
    window: impl Fn(&T) -> &str,
    refuse: impl Fn(T),
    run: impl Fn(T) -> bool,
) -> impl Fn(T) -> bool {
    move |invoke| {
        if window(&invoke) == "main" {
            return run(invoke);
        }
        refuse(invoke);
        true
    }
}

pub fn handler() -> impl Fn(Invoke<Wry>) -> bool + Send + Sync + 'static {
    guarded(
        |invoke: &Invoke<Wry>| invoke.message.webview_ref().label(),
        |invoke| {
            let error = Error::new(ErrorCode::PermissionDenied, "this window has no commands");
            invoke.resolver.reject(error);
        },
        commands(),
    )
}

fn commands() -> impl Fn(Invoke<Wry>) -> bool + Send + Sync + 'static {
    tauri::generate_handler![
        op_cancel,
        updates_enabled,
        update_prepare,
        update_restart,
        vault::vault_status,
        vault::vault_create,
        vault::vault_unlock,
        vault::vault_unlock_keychain,
        vault::vault_recover,
        vault::vault_lock,
        vault::vault_change_password,
        vault::vault_set_keychain,
        vault::vault_touch,
        device::device_pick,
        device::device_pick_save,
        device::device_deliver,
        device::device_bars,
        device::device_hide,
        device::device_keys,
        device::device_latest_version,
        entities::entity_list,
        entities::entity_save,
        entities::entity_delete,
        entities::secret_set,
        entities::secret_reveal,
        entities::secret_copy,
        entities::secret_delete,
        credentials::credential_totp,
        credentials::credential_totp_copy,
        credentials::credential_totp_check,
        credentials::password_generate,
        entities::preferences_get,
        entities::preferences_set,
        entities::keymap_get,
        entities::keymap_set,
        entities::session_get,
        entities::session_set,
        global_shortcut_set,
        notification_show,
        import::import_preview,
        import::import_run,
        ssh::ssh_config_preview,
        ssh::ssh_config_import,
        ssh::ssh_connections,
        ssh::ssh_disconnect,
        ssh::ssh_answer_host_key,
        ssh::ssh_answer_prompt,
        ssh::ssh_forget_host_key,
        ssh::snippet_run,
        ssh::forward_list,
        ssh::forward_start,
        ssh::forward_stop,
        terminal::terminal_open,
        terminal::terminal_shells,
        terminal::terminal_branch,
        terminal::terminal_file,
        terminal::terminal_complete,
        terminal::terminal_write,
        terminal::terminal_resize,
        terminal::terminal_ack,
        terminal::terminal_close,
        terminal::terminal_paste_secret,
        terminal::terminal_send_snippet,
        terminal::terminal_history_add,
        terminal::terminal_history,
        terminal::terminal_history_clear,
        terminal::terminal_clipboard,
        terminal::terminal_send_files,
        files::file_list,
        files::file_create_dir,
        files::file_create,
        files::file_rename,
        files::file_delete,
        files::file_chmod,
        files::file_search,
        files::file_read_text,
        files::file_write_text,
        files::file_edit_external,
        files::file_external_overwrite,
        files::folder_compare,
        files::folder_apply,
        files::transfer_subscribe,
        files::transfer_enqueue,
        files::transfer_pause,
        files::transfer_resume,
        files::transfer_retry,
        files::transfer_cancel,
        files::transfer_resolve,
        files::transfer_clear_finished,
        db::db_test,
        db::db_open,
        db::db_close,
        db::db_children,
        db::db_completion,
        db::db_ddl,
        db::db_statement_at,
        db::db_inspect,
        db::db_execute,
        db::db_fetch_more,
        db::db_cancel,
        db::db_explain,
        db::db_preview_edits,
        db::db_apply_edits,
        db::db_export,
        db::db_csv_preview,
        db::db_csv_import,
        db::db_history,
        db::db_history_clear,
        db::db_dump,
        db::db_restore,
        desktop::desktop_open,
        desktop::desktop_input,
        desktop::desktop_resize,
        desktop::desktop_ack,
        desktop::desktop_clipboard,
        desktop::desktop_close,
        desktop::desktop_read_rdp,
        ssh::x11_status,
        terminal::serial_ports,
        terminal::serial_port_get,
        terminal::serial_port_set,
        notes::notebook_list,
        notes::notebook_save,
        notes::notebook_delete,
        notes::notes_tree,
        notes::note_get,
        notes::note_create,
        notes::note_save,
        notes::note_folder_ensure,
        notes::notes_rename,
        notes::notes_move,
        notes::notes_trash,
        notes::notes_restore,
        notes::notes_purge,
        notes::note_links,
        notes::note_unlinked,
        notes::note_anchors,
        notes::notes_resolve,
        notes::notes_link_text,
        notes::notes_tags,
        notes::notes_properties,
        notes::notes_property_values,
        notes::notes_search,
        notes::notes_graph,
        notes::notes_for_entity,
        notes::notes_base_query,
        notes::note_file_add,
        notes::note_file_add_path,
        notes::note_file_read,
        notes::note_file_export,
        notes::note_versions,
        notes::note_version,
        notes::note_version_keep,
        notes::obsidian_vaults,
        notes::obsidian_preview,
        notes::obsidian_import,
        notes::notes_export,
        api::api_collections,
        api::api_collection_save,
        api::api_collection_delete,
        api::api_collection_duplicate,
        api::api_tree,
        api::api_folder_save,
        api::api_request_get,
        api::api_request_save,
        api::api_draft_set,
        api::api_items_move,
        api::api_items_delete,
        api::api_item_duplicate,
        api::api_search,
        api::api_examples,
        api::api_example_save,
        api::api_example_delete,
        api::api_environments,
        api::api_environment_save,
        api::api_environment_delete,
        api::api_local_get,
        api::api_environment_select,
        api::api_local_value_set,
        api::api_variables,
        api::api_scripts,
        api::api_scripts_allow,
        api::api_files_allow,
        api::api_send,
        api::api_response_text,
        api::api_response_bytes,
        api::api_response_save,
        api::api_response_close,
        api::api_preview_open,
        api::api_certificate_trust,
        api::api_oauth2_token,
        api::api_stream_open,
        api::api_stream_send,
        api::api_stream_close,
        api::api_grpc_services,
        api::api_history,
        api::api_history_get,
        api::api_history_clear,
        api::api_cookies,
        api::api_cookie_set,
        api::api_cookie_delete,
        api::api_code_targets,
        api::api_code,
        api::api_parse_curl,
        api::api_import_preview,
        api::api_import,
        api::api_export,
        api::api_environment_export,
        api::api_spec_compare,
        api::api_spec_apply,
        api::api_link_create,
        api::api_link_open,
        api::api_link_detach,
        api::api_link_locate,
        api::api_run,
        api::api_run_report,
        containers::container_engines,
        containers::container_watch,
        containers::container_action,
        containers::container_inspect,
        containers::container_env,
        containers::container_logs,
        containers::container_resources,
        containers::container_resource_remove,
        observe::observe_capabilities,
        observe::observe_test,
        observe::observe_query,
        observe::observe_catalog,
        observe::observe_catalog_draft,
        observe::observe_error,
        observe::observe_trace,
        observe::observe_overview,
        observe::observe_search,
        observe::observe_host_summary,
        observe::dashboard_export,
        observe::dashboard_import,
        boards::board_capabilities,
        boards::board_test,
        boards::board_list,
        boards::board_open,
        boards::board_cards,
        boards::board_card,
        boards::board_move_plan,
        boards::board_move,
        boards::board_card_edit,
        boards::board_comment,
        boards::board_checklist,
        boards::board_child_add,
        boards::board_history,
        boards::board_attach,
        boards::board_attachment_read,
        boards::board_attachment_save,
        boards::board_inbox,
        boards::board_find,
        boards::board_locate,
        boards::board_branch,
        boards::board_card_types,
        boards::board_new_card_fields,
        boards::board_card_create,
        boards::board_people,
        boards::board_labels,
        boards::board_priorities,
        forge::forge_capabilities,
        forge::forge_test,
        forge::forge_inbox,
        forge::forge_pulls,
        forge::forge_pull,
        forge::forge_threads,
        forge::forge_diff,
        forge::forge_pipeline,
        forge::forge_job_log,
        mcp::mcp_status,
        mcp::mcp_config_get,
        mcp::mcp_config_set,
        mcp::mcp_start,
        mcp::mcp_stop,
        mcp::mcp_token,
        mcp::mcp_activity,
        mcp::mcp_activity_clear,
        mcp::mcp_answer,
        forge::forge_act,
        forge::forge_run_job,
        forge::forge_projects,
        forge::forge_project,
        forge::forge_branches,
        forge::forge_people,
        forge::forge_pipelines,
        forge::forge_create_pull,
        forge::forge_issues,
        forge::forge_issue,
        forge::forge_issue_threads,
        forge::forge_act_on_issue,
        forge::forge_create_issue,
        forge::forge_renew_token,
        sync::sync_status,
        sync::sync_configure,
        sync::sync_join,
        sync::sync_oauth,
        sync::sync_oauth_configured,
        sync::sync_disable,
        sync::sync_now,
        sync::sync_set_include_secrets,
        sync::sync_devices,
        sync::sync_remove_device,
        sync::sync_rotate_key,
        sync::sync_conflicts,
        sync::sync_restore_conflict,
        sync::sync_dismiss_conflict,
        sync::backup_export,
        sync::backup_import,
    ]
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::collections::BTreeSet;

    #[test]
    fn only_the_main_window_has_commands() {
        let (ran, refused) = (Cell::new(0), Cell::new(0));
        let handle = super::guarded(
            |window: &&str| window,
            |_| refused.set(refused.get() + 1),
            |_| {
                ran.set(ran.get() + 1);
                true
            },
        );
        for window in ["api-preview-0", "main2", "Main", ""] {
            assert!(handle(window));
        }
        assert_eq!((ran.get(), refused.get()), (0, 4));
        assert!(handle("main"));
        assert_eq!((ran.get(), refused.get()), (1, 4));
    }

    /// Every command in the TypeScript contract exists here, and vice versa.
    #[test]
    fn contract_and_handler_match() {
        let contract = include_str!("../../../src/ipc/commands.ts");
        let wanted: BTreeSet<&str> = contract
            .split("invoke<")
            .skip(1)
            .filter_map(|s| s.split_once("(\"")?.1.split('"').next())
            .collect();
        let source = include_str!("mod.rs");
        let list = source
            .split_once("generate_handler![")
            .and_then(|(_, rest)| rest.split_once(']'))
            .map(|(list, _)| list)
            .unwrap();
        let have: BTreeSet<&str> = list
            .split(',')
            .filter_map(|s| s.trim().rsplit("::").next())
            .filter(|s| !s.is_empty())
            .collect();
        assert!(
            wanted.len() > 80,
            "reading the contract failed: {}",
            wanted.len()
        );
        assert_eq!(wanted, have);
    }
}

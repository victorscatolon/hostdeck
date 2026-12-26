//! Thin layer between the UI and the core: commands, events and lifecycle.
mod api_preview;
mod boards;
#[cfg(desktop)]
mod clipboard;
mod commands;
mod containers;
mod delegate;
mod events;
#[cfg(desktop)]
mod external;
mod forge;
#[cfg(desktop)]
mod global_shortcut;
mod local;
mod mcp;
#[cfg(mobile)]
mod mobile;
#[cfg(desktop)]
mod notify;
mod observe;
#[cfg(desktop)]
mod pasted;
#[cfg(desktop)]
mod relaunch;
mod resolve;
mod state;

use state::AppState;
use std::path::PathBuf;
use tauri::{Manager, RunEvent, WindowEvent, Wry};

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    init_log();
    portopus_db::install_crypto();
    let context = context();
    let updates = context.config().plugins.0.contains_key("updater");
    let app = plugins(tauri::Builder::default(), updates)
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .register_uri_scheme_protocol(api_preview::SCHEME, |context, request| {
            api_preview::serve(&context, &request)
        })
        .on_window_event(|window, event| {
            // The previews would keep the app open.
            if window.label() == "main" && matches!(event, WindowEvent::Destroyed) {
                api_preview::close_all(window.app_handle());
            }
        })
        .setup(move |app| {
            let dir = data_dir(app)?;
            let handle = app.handle().clone();
            let state = tauri::async_runtime::block_on(AppState::start(
                events::emitter(&handle),
                dir,
                updates,
            ))?;
            app.manage(state);
            events::forward(&handle);
            Ok(())
        })
        .invoke_handler(commands::handler())
        .build(context);
    match app {
        Ok(app) => app.run(|app, event| {
            let Some(state) = app.try_state::<AppState>() else {
                return;
            };
            match event {
                RunEvent::Exit => tauri::async_runtime::block_on(state.shutdown_in_time()),
                #[cfg(mobile)]
                RunEvent::Resumed => mobile::resumed(app),
                _ => {}
            }
        }),
        Err(e) => {
            tracing::error!("could not start: {e}");
            std::process::exit(1);
        }
    }
}

#[cfg(desktop)]
fn plugins(builder: tauri::Builder<Wry>, updates: bool) -> tauri::Builder<Wry> {
    let builder = builder
        .plugin(tauri_plugin_single_instance::init(|app, _, _| {
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.unminimize();
                let _ = window.set_focus();
            }
        }))
        .plugin(
            tauri_plugin_window_state::Builder::default()
                .with_state_flags(window_flags())
                .with_filter(|label| label == "main")
                .build(),
        )
        .plugin(global_shortcut::plugin());
    // Without a public key and address (only the release build has them) the plugin does not start.
    if updates {
        return builder.plugin(tauri_plugin_updater::Builder::new().build());
    }
    builder
}

#[cfg(mobile)]
fn plugins(builder: tauri::Builder<Wry>, _: bool) -> tauri::Builder<Wry> {
    builder.plugin(mobile::plugin())
}

fn context() -> tauri::Context {
    tauri::generate_context!()
}

/// The process an AI agent starts, with `--mcp`. The data folder comes next when it is not the usual.
pub fn mcp_bridge(dir: Option<PathBuf>) -> std::process::ExitCode {
    let dir = dir
        .or_else(chosen_data_dir)
        .or_else(|| Some(dirs::data_dir()?.join(&context().config().identifier)));
    match dir {
        Some(dir) => portopus_mcp::bridge_main(&dir),
        None => std::process::ExitCode::FAILURE,
    }
}

/// Visibility belongs to the UI, which only shows the window once the theme is applied.
#[cfg(desktop)]
fn window_flags() -> tauri_plugin_window_state::StateFlags {
    tauri_plugin_window_state::StateFlags::all() - tauri_plugin_window_state::StateFlags::VISIBLE
}

/// `PORTOPUS_DATA_DIR` isolates the data in tests and portable installations. The name it had before
/// still works: ignoring it would open an empty vault.
fn chosen_data_dir() -> Option<PathBuf> {
    std::env::var_os("PORTOPUS_DATA_DIR")
        .or_else(|| std::env::var_os("HOSTDECK_DATA_DIR"))
        .map(Into::into)
}

fn data_dir(app: &tauri::App) -> tauri::Result<PathBuf> {
    match chosen_data_dir() {
        Some(dir) => Ok(dir),
        None => app.path().app_data_dir(),
    }
}

fn init_log() {
    use tracing_subscriber::EnvFilter;
    // russh logs signature data at debug level, and the RDP libraries log the password and what was
    // copied: the limit holds even with PORTOPUS_LOG.
    let filter = EnvFilter::try_from_env("PORTOPUS_LOG").unwrap_or_else(|_| EnvFilter::new("warn"));
    let filter = [
        "russh=warn",
        "russh_sftp=warn",
        "sqlx=warn",
        "sspi=warn",
        "ironrdp=warn",
    ]
    .iter()
    .filter_map(|d| d.parse().ok())
    .fold(filter, EnvFilter::add_directive);
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .try_init();
}

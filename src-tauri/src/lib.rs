//! Camada fina entre a interface e o núcleo: comandos, eventos e ciclo de vida.
mod clipboard;
mod commands;
mod delegate;
mod events;
mod external;
mod resolve;
mod state;

use state::AppState;
use std::path::PathBuf;
use std::time::Duration;
use tauri::{Manager, RunEvent};

/// Tempo máximo para encerrar conexões e gravar o que falta ao sair.
const SHUTDOWN: Duration = Duration::from_secs(8);

pub fn run() {
    init_log();
    let context = tauri::generate_context!();
    let updates = context.config().plugins.0.contains_key("updater");
    let mut builder = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _, _| {
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.unminimize();
                let _ = window.set_focus();
            }
        }))
        .plugin(
            tauri_plugin_window_state::Builder::default()
                .with_state_flags(window_flags())
                .build(),
        )
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_process::init());
    // Sem chave pública e endereço (só o build de release os tem) o plugin não inicia.
    if updates {
        builder = builder.plugin(tauri_plugin_updater::Builder::new().build());
    }
    let app = builder
        .setup(move |app| {
            let dir = data_dir(app)?;
            let handle = app.handle().clone();
            let state = tauri::async_runtime::block_on(AppState::start(&handle, dir, updates))?;
            app.manage(state);
            events::forward(&handle);
            Ok(())
        })
        .invoke_handler(commands::handler())
        .build(context);
    match app {
        Ok(app) => app.run(|app, event| {
            if let RunEvent::Exit = event
                && let Some(state) = app.try_state::<AppState>()
            {
                tauri::async_runtime::block_on(async {
                    if tokio::time::timeout(SHUTDOWN, state.shutdown())
                        .await
                        .is_err()
                    {
                        tracing::warn!("shutdown took too long");
                    }
                });
            }
        }),
        Err(e) => {
            tracing::error!("could not start: {e}");
            std::process::exit(1);
        }
    }
}

/// A visibilidade fica com a interface, que só mostra a janela com o tema aplicado.
fn window_flags() -> tauri_plugin_window_state::StateFlags {
    tauri_plugin_window_state::StateFlags::all() - tauri_plugin_window_state::StateFlags::VISIBLE
}

/// `HOSTDECK_DATA_DIR` isola os dados em testes e em instalações portáteis.
fn data_dir(app: &tauri::App) -> tauri::Result<PathBuf> {
    match std::env::var_os("HOSTDECK_DATA_DIR") {
        Some(dir) => Ok(dir.into()),
        None => app.path().app_data_dir(),
    }
}

fn init_log() {
    use tracing_subscriber::EnvFilter;
    // O russh registra dados de assinatura em debug: o limite vale mesmo com RUST_LOG.
    let filter = EnvFilter::try_from_env("HOSTDECK_LOG").unwrap_or_else(|_| EnvFilter::new("warn"));
    let filter = ["russh=warn", "russh_sftp=warn", "sqlx=warn"]
        .iter()
        .filter_map(|d| d.parse().ok())
        .fold(filter, EnvFilter::add_directive);
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .try_init();
}

//! Shortcut that works with any program in front: shows the window, or minimizes it when it
//! already has the focus.
use portopus_core::{Error, ErrorCode, Result};
use tauri::plugin::TauriPlugin;
use tauri::{AppHandle, Manager, Wry};
use tauri_plugin_global_shortcut::{Builder, GlobalShortcutExt, Shortcut, ShortcutState};

pub fn plugin() -> TauriPlugin<Wry> {
    Builder::new()
        .with_handler(|app, _, event| {
            if event.state == ShortcutState::Pressed {
                toggle(app);
            }
        })
        .build()
}

fn toggle(app: &AppHandle) {
    let Some(window) = app.get_webview_window("main") else {
        return;
    };
    let in_front = window.is_focused().unwrap_or(false) && !window.is_minimized().unwrap_or(false);
    let done = if in_front {
        window.minimize()
    } else {
        window
            .unminimize()
            .and_then(|()| window.show())
            .and_then(|()| window.set_focus())
    };
    if let Err(e) = done {
        tracing::warn!("could not switch the window: {e}");
    }
}

/// From the format of the UI ("Mod+Shift+K") to the plugin's.
fn parse(combo: &str) -> Result<Shortcut> {
    let text = combo
        .replace("Mod", "CommandOrControl")
        .replace("Meta", "Super");
    text.parse()
        .map_err(|e| Error::invalid(format!("shortcut {combo}: {e}")))
}

/// Replaces the current one. Empty leaves none.
pub fn set(app: &AppHandle, combo: &str) -> Result<()> {
    let shortcuts = app.global_shortcut();
    let wanted = (!combo.is_empty()).then(|| parse(combo)).transpose()?;
    let failed = |e: tauri_plugin_global_shortcut::Error| {
        Error::new(ErrorCode::Io, "the shortcut could not be registered").with_detail(e.to_string())
    };
    shortcuts.unregister_all().map_err(failed)?;
    match wanted {
        Some(shortcut) => shortcuts.register(shortcut).map_err(failed),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_the_combinations_of_the_interface() {
        for combo in [
            "Mod+Alt+T",
            "Ctrl+Shift+Space",
            "F12",
            "Meta+Left",
            "Mod+,",
            "Alt+1",
        ] {
            assert!(parse(combo).is_ok(), "{combo}");
        }
        assert!(parse("Mod+").is_err());
    }
}

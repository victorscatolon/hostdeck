//! Notifications of the system. See docs/decisions/0126-system-notifications.md.
use crate::events::emit;
use notify_rust::{Notification, NotificationResponse};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager};

const MAX_TITLE: usize = 100;
const MAX_BODY: usize = 240;

/// `target` goes back to the UI when the user clicks; the core does not read it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Notice {
    pub title: String,
    pub body: String,
    pub target: String,
}

/// Returns at once: some systems only answer when the notification goes away.
pub fn show(app: &AppHandle, notice: Notice) {
    let app = app.clone();
    std::thread::spawn(move || {
        if let Err(e) = wait(&app, &notice) {
            tracing::warn!("notification not shown: {e}");
        }
    });
}

fn wait(app: &AppHandle, notice: &Notice) -> notify_rust::error::Result<()> {
    let mut notification = Notification::new();
    notification
        .summary(&clean(&notice.title, MAX_TITLE))
        .body(&body(&notice.body));
    identify(app, &mut notification);
    let mut clicked = false;
    notification
        .show()?
        .wait_for_response(|response: &NotificationResponse| {
            clicked = opens(response);
        })?;
    if clicked {
        open(app, &notice.target);
    }
    Ok(())
}

/// Linux only reports the click on the text as the action `default`.
fn opens(response: &NotificationResponse) -> bool {
    match response {
        NotificationResponse::Default => true,
        NotificationResponse::Action(key) => key == "default",
        _ => false,
    }
}

fn open(app: &AppHandle, target: &str) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    }
    emit(app, "notification:opened", target.to_owned());
}

/// One line, without the control characters a server may have sent.
fn clean(text: &str, max: usize) -> String {
    let text: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.chars().count() <= max {
        return text;
    }
    text.chars().take(max - 1).chain(['…']).collect()
}

fn body(text: &str) -> String {
    let text = clean(text, MAX_BODY);
    // On Linux the text may have markup, and part of it was written by someone else.
    if cfg!(all(unix, not(target_os = "macos"))) {
        return text
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;");
    }
    text
}

/// The system shows the name and the icon of the installed app. Without an installation, Windows
/// refuses the identifier, and the library falls back to the one of PowerShell.
#[cfg(windows)]
fn identify(app: &AppHandle, notification: &mut Notification) {
    let built_here = std::env::current_exe().is_ok_and(|path| {
        path.parent()
            .is_some_and(|dir| dir.ends_with("target/debug") || dir.ends_with("target/release"))
    });
    if !built_here {
        notification.app_id(&app.config().identifier);
    }
}

#[cfg(target_os = "macos")]
fn identify(app: &AppHandle, _: &mut Notification) {
    // Only the first call counts; the others are refused.
    let _ = notify_rust::set_application(&app.config().identifier);
}

#[cfg(all(unix, not(target_os = "macos")))]
fn identify(_: &AppHandle, notification: &mut Notification) {
    notification
        .appname("Portopus")
        .auto_icon()
        .action("default", "Portopus");
}

#[cfg(test)]
mod tests {
    use super::*;
    use notify_rust::CloseReason;

    #[test]
    fn the_text_is_one_short_line() {
        assert_eq!(clean(" a\r\n\tb \u{1b}[31m c", 50), "a b [31m c");
        assert_eq!(clean("ação longa", 5), "ação…");
        assert_eq!(clean("exact", 5), "exact");
    }

    #[test]
    fn only_a_click_opens() {
        assert!(opens(&NotificationResponse::Default));
        assert!(opens(&NotificationResponse::Action("default".into())));
        assert!(!opens(&NotificationResponse::Closed(CloseReason::Expired)));
    }
}

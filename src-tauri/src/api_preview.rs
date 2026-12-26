//! Window for the HTML of a response or of `pm.visualizer`. The page is hostile: it has no command,
//! no network and nowhere to go.
use portopus_api::ApiPreview;
#[cfg(desktop)]
use portopus_core::Error;
use portopus_core::Result;
use std::collections::HashMap;
#[cfg(desktop)]
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use tauri::http::{Request, Response, StatusCode};
#[cfg(desktop)]
use tauri::webview::NewWindowResponse;
use tauri::{AppHandle, Manager, UriSchemeContext, Wry};
#[cfg(desktop)]
use tauri::{Url, WebviewUrl, WebviewWindowBuilder, WindowEvent};

use crate::state::{AppState, lock};

pub const SCHEME: &str = "portopus-preview";
/// No capability has a window with this name.
#[cfg(desktop)]
const PREFIX: &str = "api-preview-";
#[cfg(desktop)]
const MAX_OPEN: usize = 8;

/// Content of the open windows, by their label.
#[derive(Default)]
pub struct Previews {
    #[cfg(desktop)]
    next: AtomicU64,
    open: Mutex<HashMap<String, Arc<ApiPreview>>>,
}

/// What the page may do. Even its own scripts, when allowed, have no address to talk to.
fn policy(visualizer: bool) -> String {
    let (scripts, sandbox) = match visualizer {
        true => ("script-src 'unsafe-inline'; ", "sandbox allow-scripts"),
        false => ("", "sandbox"),
    };
    format!(
        "default-src 'none'; {scripts}style-src 'unsafe-inline'; img-src data:; font-src data:; \
         base-uri 'none'; form-action 'none'; frame-ancestors 'none'; webrtc 'block'; {sandbox}"
    )
}

fn answer(preview: Option<Arc<ApiPreview>>, path: &str) -> Response<Vec<u8>> {
    let mut response = Response::builder()
        .header("X-Content-Type-Options", "nosniff")
        .header("Referrer-Policy", "no-referrer")
        .header("X-DNS-Prefetch-Control", "off")
        .header("Cache-Control", "no-store");
    let mut body = Vec::new();
    match preview.filter(|_| path == "/") {
        Some(preview) => {
            response = response
                .header("Content-Type", &preview.content_type)
                .header("Content-Security-Policy", policy(preview.visualizer));
            body.clone_from(&preview.html);
        }
        None => response = response.status(StatusCode::NOT_FOUND),
    }
    response.body(body).unwrap_or_else(|_| {
        let mut wrong = Response::new(Vec::new());
        *wrong.status_mut() = StatusCode::INTERNAL_SERVER_ERROR;
        wrong
    })
}

/// Each window only gets its own content.
pub fn serve(context: &UriSchemeContext<'_, Wry>, request: &Request<Vec<u8>>) -> Response<Vec<u8>> {
    let preview = context
        .app_handle()
        .try_state::<AppState>()
        .and_then(|state| {
            lock(&state.previews.open)
                .get(context.webview_label())
                .cloned()
        });
    answer(preview, request.uri().path())
}

/// On Windows the scheme becomes the host of an address of `http`.
#[cfg(desktop)]
fn is_own(url: &Url) -> bool {
    let own = url.scheme() == SCHEME && url.host_str() == Some("localhost");
    let windows = url.scheme() == "http"
        && url
            .host_str()
            .and_then(|h| h.strip_prefix(SCHEME))
            .is_some_and(|rest| rest == ".localhost");
    (own || windows) && url.path() == "/" && url.port().is_none()
}

/// Every page has its own screen, out of the reach of the bridge the main one has with the core.
#[cfg(mobile)]
pub fn open(_: &AppHandle, preview: ApiPreview) -> Result<()> {
    crate::mobile::device()?.preview(&preview, &policy(preview.visualizer))
}

#[cfg(desktop)]
pub fn open(app: &AppHandle, preview: ApiPreview) -> Result<()> {
    let state = app.state::<AppState>();
    let previews = &state.previews;
    let label = format!("{PREFIX}{}", previews.next.fetch_add(1, Ordering::Relaxed));
    let url = Url::parse(&format!("{SCHEME}://localhost/"))
        .map_err(|e| Error::internal(format!("address of the preview: {e}")))?;
    {
        let mut open = lock(&previews.open);
        if open.len() >= MAX_OPEN {
            return Err(Error::invalid("too many previews are open"));
        }
        open.insert(label.clone(), Arc::new(preview));
    }
    let mut window = WebviewWindowBuilder::new(app, &label, WebviewUrl::CustomProtocol(url))
        .title("Portopus")
        .inner_size(960.0, 720.0)
        .on_navigation(is_own)
        .on_new_window(|_, _| NewWindowResponse::Deny)
        .on_download(|_, _| false)
        .disable_drag_drop_handler()
        .devtools(false);
    // WebView2 only shares the data folder between windows with the same arguments.
    let main = app.config().app.windows.iter().find(|w| w.label == "main");
    if let Some(arguments) = main.and_then(|w| w.additional_browser_args.as_deref()) {
        window = window.additional_browser_args(arguments);
    }
    match window.build() {
        Ok(window) => {
            let app = app.clone();
            window.on_window_event(move |event| {
                if let WindowEvent::Destroyed = event {
                    lock(&app.state::<AppState>().previews.open).remove(&label);
                }
            });
            Ok(())
        }
        Err(e) => {
            lock(&previews.open).remove(&label);
            Err(Error::internal(format!("could not open the window: {e}")))
        }
    }
}

/// On locking, and when the main window goes away.
pub fn close_all(app: &AppHandle) {
    #[cfg(mobile)]
    crate::mobile::close_previews();
    let Some(state) = app.try_state::<AppState>() else {
        return;
    };
    let labels: Vec<String> = lock(&state.previews.open).drain().map(|(l, _)| l).collect();
    for window in labels.iter().filter_map(|l| app.get_webview_window(l)) {
        if let Err(e) = window.destroy() {
            tracing::warn!("a preview did not close: {e}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn preview(visualizer: bool) -> Option<Arc<ApiPreview>> {
        Some(Arc::new(ApiPreview {
            html: b"<p>".to_vec(),
            content_type: "text/html; charset=utf-8".into(),
            visualizer,
        }))
    }

    #[test]
    fn the_page_is_isolated() {
        for visualizer in [false, true] {
            let got = answer(preview(visualizer), "/");
            assert_eq!(got.body(), b"<p>");
            let policy = got.headers()["Content-Security-Policy"].to_str().unwrap();
            assert!(policy.starts_with("default-src 'none';"));
            assert_eq!(policy.contains("script"), visualizer, "{policy}");
            assert!(policy.contains("; sandbox") && !policy.contains("same-origin"));
            assert!(!policy.contains("http") && !policy.contains('*'));
        }
        assert_eq!(answer(None, "/").status(), StatusCode::NOT_FOUND);
        let other = answer(preview(false), "/other");
        assert_eq!(other.status(), StatusCode::NOT_FOUND);
        assert!(other.body().is_empty());
    }

    #[test]
    fn only_goes_to_its_own_address() {
        for (url, own) in [
            ("portopus-preview://localhost/", true),
            ("http://portopus-preview.localhost/", true),
            ("http://portopus-preview.localhost.evil.test/", false),
            ("http://portopus-preview.localhost:8080/", false),
            ("http://tauri.localhost/", false),
            ("tauri://localhost/", false),
            ("https://evil.test/", false),
            ("data:text/html,x", false),
            ("file:///c:/", false),
            ("about:blank", false),
        ] {
            assert_eq!(is_own(&Url::parse(url).unwrap()), own, "{url}");
        }
    }

    /// The permissions are given by the name of the window.
    #[test]
    fn no_capability_covers_it() {
        let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/capabilities");
        let mut seen = 0;
        for file in std::fs::read_dir(folder).unwrap() {
            let text = std::fs::read_to_string(file.unwrap().path()).unwrap();
            let value: serde_json::Value = serde_json::from_str(&text).unwrap();
            assert_eq!(value["windows"], serde_json::json!(["main"]));
            assert!(value.get("webviews").is_none() && value.get("remote").is_none());
            seen += 1;
        }
        assert!(seen > 0);
    }
}

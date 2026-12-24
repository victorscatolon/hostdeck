use crate::state::lock;
use hostdeck_core::{Error, ErrorCode, Result, Secret};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Copies secrets without going through the UI and clears them later, if they are still the current
/// content.
#[derive(Default)]
pub struct SecretClipboard {
    // On Linux the content vanishes when the object is dropped, which is why it stays here.
    inner: Mutex<Option<(arboard::Clipboard, Secret)>>,
}

fn failed(e: arboard::Error) -> Error {
    Error::new(ErrorCode::Io, format!("clipboard: {e}"))
}

impl SecretClipboard {
    pub fn copy(self: &Arc<Self>, value: Secret, clear_after: Option<Duration>) -> Result<()> {
        let mut clipboard = arboard::Clipboard::new().map_err(failed)?;
        write(&mut clipboard, value.expose()).map_err(failed)?;
        *lock(&self.inner) = Some((clipboard, value.clone()));
        if let Some(after) = clear_after {
            let me = Arc::downgrade(self);
            tauri::async_runtime::spawn(async move {
                tokio::time::sleep(after).await;
                if let Some(me) = me.upgrade() {
                    me.clear(Some(&value));
                }
            });
        }
        Ok(())
    }

    pub fn clear_now(&self) {
        self.clear(None);
    }

    /// With `only`, does not touch a secret copied later, which has its own deadline.
    fn clear(&self, only: Option<&Secret>) {
        let mut inner = lock(&self.inner);
        if inner
            .as_ref()
            .is_none_or(|(_, held)| only.is_some_and(|o| o != held))
        {
            return;
        }
        if let Some((mut clipboard, held)) = inner.take()
            && clipboard.get_text().is_ok_and(|now| now == held.expose())
        {
            let _ = clipboard.clear();
        }
    }
}

/// Out of the clipboard history and the cloud, where the system allows it.
fn write(clipboard: &mut arboard::Clipboard, text: &str) -> Result<(), arboard::Error> {
    let set = clipboard.set();
    #[cfg(windows)]
    let set = {
        use arboard::SetExtWindows;
        set.exclude_from_cloud()
            .exclude_from_history()
            .exclude_from_monitoring()
    };
    #[cfg(target_os = "macos")]
    let set = {
        use arboard::SetExtApple;
        set.exclude_from_history()
    };
    #[cfg(all(unix, not(target_os = "macos")))]
    let set = {
        use arboard::SetExtLinux;
        set.exclude_from_history()
    };
    set.text(text)
}

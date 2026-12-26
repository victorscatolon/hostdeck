//! What a phone does in its own way: choosing files, the colour of the bars and new versions. On a
//! computer the interface uses the dialogs and the updater of Tauri.
use portopus_core::Result;
use serde::{Deserialize, Serialize};

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PickOptions {
    pub multiple: bool,
    pub directory: bool,
    /// The path is saved in a record, so the copy has to stay.
    pub keep: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LatestVersion {
    pub version: String,
    pub url: String,
}

/// Paths of copies that belong to the app: Android only gives addresses the core cannot open.
#[tauri::command]
pub async fn device_pick(options: PickOptions) -> Result<Vec<String>> {
    imp::pick(options).await
}

/// Asks where to save, and returns the path where the core writes. `device_deliver` takes it there.
#[tauri::command]
pub async fn device_pick_save(name: String, directory: bool) -> Result<Option<String>> {
    imp::pick_save(name, directory).await
}

/// `written: false` gives up, and does not leave an empty file behind.
#[tauri::command]
pub async fn device_deliver(path: String, written: bool) -> Result<()> {
    imp::deliver(path, written).await
}

/// Colour behind the bars of the system, and whether what is written on them is light.
#[tauri::command]
pub async fn device_bars(color: String, dark: bool) -> Result<()> {
    imp::bars(color, dark).await
}

/// `raw`: the field in focus takes keys, not text to correct. `show` opens the keyboard of the screen.
#[tauri::command]
pub async fn device_keys(raw: bool, show: bool) -> Result<()> {
    imp::keys(raw, show).await
}

/// Leaves the app without ending what is open.
#[tauri::command]
pub async fn device_hide() -> Result<()> {
    imp::hide().await
}

/// The published version, if it is newer than this one.
#[tauri::command]
pub async fn device_latest_version() -> Result<Option<LatestVersion>> {
    imp::latest_version().await
}

#[cfg(mobile)]
use crate::mobile as imp;

#[cfg(desktop)]
#[allow(clippy::unused_async)]
mod imp {
    use super::{LatestVersion, PickOptions};
    use crate::commands::unsupported;
    use portopus_core::Result;

    pub async fn pick(_: PickOptions) -> Result<Vec<String>> {
        Err(unsupported())
    }
    pub async fn pick_save(_: String, _: bool) -> Result<Option<String>> {
        Err(unsupported())
    }
    pub async fn deliver(_: String, _: bool) -> Result<()> {
        Err(unsupported())
    }
    pub async fn bars(_: String, _: bool) -> Result<()> {
        Err(unsupported())
    }
    pub async fn keys(_: bool, _: bool) -> Result<()> {
        Err(unsupported())
    }
    pub async fn hide() -> Result<()> {
        Err(unsupported())
    }
    pub async fn latest_version() -> Result<Option<LatestVersion>> {
        Err(unsupported())
    }
}

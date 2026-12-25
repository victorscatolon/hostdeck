//! What the UI and a remote desktop session exchange, besides the pictures.
use crate::Error;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// Keyboard and pointer. The positions are pixels of the remote screen.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    tag = "type"
)]
#[ts(export)]
pub enum DesktopInput {
    /// `code` and `key` are those of the browser's `KeyboardEvent`: RDP uses the position of the key
    /// and VNC the symbol it produces.
    Key {
        code: String,
        key: String,
        down: bool,
    },
    /// `buttons` has the same bits as `MouseEvent.buttons`: 1 left, 2 right, 4 middle, 8 back,
    /// 16 forward.
    Pointer { x: u16, y: u16, buttons: u8 },
    /// Steps of the wheel; positive is down and right.
    Wheel { x: u16, y: u16, dx: i8, dy: i8 },
    /// Releases everything that is held, such as when the pane loses the focus.
    ReleaseAll,
}

/// Control events; the pictures go as bytes on the same channel.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    tag = "type"
)]
#[ts(export)]
pub enum DesktopEvent {
    /// Always the first one.
    Connected {
        width: u16,
        height: u16,
        /// Name the server gives to the screen.
        name: String,
        /// The connection is not encrypted and does not go through an SSH host.
        insecure: bool,
        can_resize: bool,
    },
    /// Text copied on the remote computer.
    Clipboard {
        text: String,
    },
    Bell,
    /// Always the last one. Without an error, the remote computer ended the session.
    Disconnected {
        error: Option<Error>,
    },
}

use hostdeck_core::{Error, Result};
use std::path::Path;
use std::process::{Command, Stdio};

/// Opens in a text editor. The program associated with the extension is not used: a `.bat` or
/// `.lnk` coming from a server would be executed.
pub fn open_in_editor(path: &Path, editor: Option<&str>) -> Result<()> {
    let mut command = match editor.filter(|e| !e.trim().is_empty()) {
        // On macOS a chosen editor is an `.app` folder.
        Some(app) if cfg!(target_os = "macos") && app.trim_end_matches('/').ends_with(".app") => {
            let mut c = Command::new("open");
            c.args(["-a", app]);
            c
        }
        Some(program) => Command::new(program),
        None => default_editor(),
    };
    let mut child = command
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| {
            let e = Error::from(e);
            Error::new(e.code, format!("could not start the editor: {}", e.message))
        })?;
    // Waits for the end so as not to leave a zombie process on Unix.
    std::thread::spawn(move || child.wait());
    Ok(())
}

fn default_editor() -> Command {
    if cfg!(windows) {
        Command::new("notepad.exe")
    } else if cfg!(target_os = "macos") {
        let mut c = Command::new("open");
        c.arg("-t");
        c
    } else {
        Command::new("xdg-open")
    }
}

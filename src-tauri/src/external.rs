use hostdeck_core::{Error, Result};
use std::path::Path;
use std::process::{Command, Stdio};

/// Abre em um editor de texto. O programa associado à extensão não é usado: um `.bat` ou `.lnk`
/// vindo de um servidor seria executado.
pub fn open_in_editor(path: &Path, editor: Option<&str>) -> Result<()> {
    let mut command = match editor.filter(|e| !e.trim().is_empty()) {
        // No macOS um editor escolhido é uma pasta `.app`.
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
    // Espera o fim para não deixar processo zumbi no Unix.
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

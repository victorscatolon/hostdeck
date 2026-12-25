//! Restarts the app after an update.
use tauri::AppHandle;

/// On macOS, `AppHandle::restart` opens the new copy while this one is still running. The icon in the
/// Dock belongs to this process until it ends, so the new one gets a second icon. There, the app is
/// opened only after this process ends.
pub fn restart(app: &AppHandle) {
    #[cfg(target_os = "macos")]
    if let Some(bundle) = std::env::current_exe().ok().as_deref().and_then(bundle) {
        match open_after_exit(bundle) {
            Ok(()) => return app.exit(0),
            Err(e) => tracing::warn!("could not schedule the restart: {e}"),
        }
    }
    app.request_restart();
}

/// `Hostdeck.app` for `Hostdeck.app/Contents/MacOS/hostdeck`. `None` for a bare executable.
#[cfg(any(target_os = "macos", test))]
fn bundle(exe: &std::path::Path) -> Option<&std::path::Path> {
    let macos = exe.parent().filter(|p| p.ends_with("Contents/MacOS"))?;
    let bundle = macos.parent()?.parent()?;
    bundle
        .extension()
        .is_some_and(|e| e == "app")
        .then_some(bundle)
}

/// Waits for the process `$1` for up to 30 s, longer than the app takes to close. The second attempt
/// is for when the system has not noticed the end yet.
#[cfg(any(target_os = "macos", all(test, unix)))]
const WAIT_AND_OPEN: &str = r#"i=0
while kill -0 "$1" 2>/dev/null && [ "$i" -lt 300 ]; do sleep 0.1; i=$((i+1)); done
"$3" "$2" || { sleep 1; "$3" "$2"; }"#;

#[cfg(target_os = "macos")]
fn open_after_exit(bundle: &std::path::Path) -> std::io::Result<()> {
    use std::os::unix::process::CommandExt;
    use std::process::{Command, Stdio};
    Command::new("/bin/sh")
        .args(["-c", WAIT_AND_OPEN, "sh"])
        .arg(std::process::id().to_string())
        .arg(bundle)
        .arg("/usr/bin/open")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        // Outlives this process and its terminal, if any.
        .process_group(0)
        .spawn()
        .map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn finds_the_bundle_of_the_executable() {
        let found = |p: &'static str| bundle(Path::new(p)).and_then(Path::to_str);
        assert_eq!(
            found("/Applications/My Deck.app/Contents/MacOS/hostdeck"),
            Some("/Applications/My Deck.app")
        );
        assert_eq!(found("/src/target/release/hostdeck"), None);
        assert_eq!(found("/opt/x/Contents/MacOS/hostdeck"), None);
    }

    #[cfg(unix)]
    #[test]
    fn opens_only_after_the_process_ends() {
        use std::process::Command;
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("My Deck.app");
        let mut app = Command::new("sleep").arg("1").spawn().unwrap();
        let mut helper = Command::new("/bin/sh")
            .args(["-c", WAIT_AND_OPEN, "sh", &app.id().to_string()])
            .arg(&out)
            .arg("touch")
            .spawn()
            .unwrap();
        std::thread::sleep(std::time::Duration::from_millis(400));
        assert!(!out.exists());
        app.wait().unwrap();
        assert!(helper.wait().unwrap().success() && out.exists());
    }
}

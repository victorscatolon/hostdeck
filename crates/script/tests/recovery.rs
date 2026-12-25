//! Alone in its file, as it ends every child of the test program.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod common;
use common::*;
use hostdeck_script::*;
use std::process::Command;
use tokio_util::sync::CancellationToken;

fn kill_children() {
    let id = std::process::id();
    let status = if cfg!(windows) {
        let children = format!(
            "Get-CimInstance Win32_Process -Filter 'ParentProcessId={id} AND Name LIKE \"hostdeck-script-host%\"'"
        );
        let kill = format!(
            "$c = @({children}); if (!$c) {{ exit 3 }}; $c | % {{ Stop-Process -Force -Id $_.ProcessId }}"
        );
        Command::new("powershell")
            .args(["-NoProfile", "-Command", &kill])
            .status()
    } else {
        Command::new("pkill")
            .args(["-KILL", "-P", &id.to_string()])
            .status()
    };
    assert!(status.unwrap().success());
}

#[tokio::test]
async fn a_process_that_died_between_scripts_is_replaced() {
    let bridge = FakeBridge::default();
    let cancel = CancellationToken::new();
    let mut session: Session = host().session();
    for _ in 0..2 {
        let run = post("pm.test('ok', () => pm.response.to.be.ok)");
        passed(&session.run(&run, &bridge, &limits(), &cancel).await);
        kill_children();
    }
}

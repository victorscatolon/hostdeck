//! Local terminal: uses the machine's own shell, without Docker.
// The helper functions stay outside `#[test]`, where clippy does not apply the exception for tests.
#![allow(clippy::unwrap_used, clippy::panic)]
#![cfg(feature = "local-terminal")]
mod common;
use common::*;
use hostdeck_core::ErrorCode;
use hostdeck_core::ssh::*;
use hostdeck_ssh::*;
use std::time::{Duration, Instant};

fn shell() -> LocalTerminalOptions {
    LocalTerminalOptions {
        program: Some(if cfg!(windows) { "cmd.exe" } else { "/bin/sh" }.into()),
        size: TerminalSize {
            cols: 120,
            rows: 30,
        },
        ..LocalTerminalOptions::default()
    }
}

async fn exit_code(rx: &mut TerminalReceiver) -> Option<u32> {
    within(20, "exit", async {
        loop {
            match rx.recv().await {
                Some(TerminalOutput::Event(TerminalEvent::Exit { code })) => break code,
                Some(_) => {}
                None => panic!("no Exit"),
            }
        }
    })
    .await
}

#[tokio::test]
async fn cwd_startup_input_and_exit_code() {
    let dir = tempfile::Builder::new()
        .prefix("hd folder ")
        .tempdir()
        .unwrap();
    let name = dir
        .path()
        .file_name()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    let (s, mut rx) = open_local_terminal(LocalTerminalOptions {
        cwd: Some(dir.path().into()),
        startup_command: Some(if cfg!(windows) { "cd" } else { "pwd" }.into()),
        ..shell()
    })
    .await
    .unwrap();
    read_until(&s, &mut rx, &name).await;
    s.resize(TerminalSize {
        cols: 100,
        rows: 40,
    });
    let sum = if cfg!(windows) {
        "set /a 40+2000\r"
    } else {
        "echo $((40+2000))\r"
    };
    s.write(sum.as_bytes()).await.unwrap();
    read_until(&s, &mut rx, "2040").await;
    s.write(b"exit 5\r").await.unwrap();
    assert_eq!(exit_code(&mut rx).await, Some(5));
    assert!(rx.recv().await.is_none());
}

#[tokio::test]
async fn default_shell_starts() {
    let (s, mut rx) = open_local_terminal(LocalTerminalOptions::default())
        .await
        .unwrap();
    s.write(b"echo $(40+2000)$((40+2000))\r").await.unwrap();
    read_until(&s, &mut rx, "2040").await;
}

#[tokio::test]
async fn missing_program_and_directory_are_errors() {
    let missing = LocalTerminalOptions {
        program: Some("hostdeck-no-such".into()),
        ..shell()
    };
    assert!(open_local_terminal(missing).await.is_err());
    let nowhere = LocalTerminalOptions {
        cwd: Some("hostdeck/no/such".into()),
        ..shell()
    };
    let e = open_local_terminal(nowhere).await.err().unwrap();
    assert_eq!(e.code, ErrorCode::NotFound);
}

/// Whoever launches the tests may have Ctrl+C disabled, and on Windows that is inherited by the
/// children. The test's shell turns it back on, to measure the terminal and not the environment.
fn interruptible_shell() -> LocalTerminalOptions {
    if !cfg!(windows) {
        return shell();
    }
    let script = "Add-Type -Name K -Namespace W -MemberDefinition \
        '[DllImport(\"kernel32.dll\")] public static extern bool SetConsoleCtrlHandler(IntPtr h, bool a);'; \
        [void][W.K]::SetConsoleCtrlHandler([IntPtr]::Zero, $false)";
    let utf16: Vec<u8> = script.encode_utf16().flat_map(u16::to_le_bytes).collect();
    LocalTerminalOptions {
        program: Some("powershell.exe".into()),
        args: ["-NoProfile", "-NoExit", "-EncodedCommand"]
            .map(String::from)
            .into_iter()
            .chain([base64(&utf16)])
            .collect(),
        ..shell()
    }
}

fn base64(data: &[u8]) -> String {
    const ABC: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    data.chunks(3)
        .flat_map(|c| {
            let n = (0..3).fold(0, |n, i| n << 8 | u32::from(*c.get(i).unwrap_or(&0)));
            (0..4).map(move |i| match i <= c.len() {
                true => ABC[(n >> (18 - 6 * i)) as usize & 63] as char,
                false => '=',
            })
        })
        .collect()
}

#[tokio::test]
async fn flood_pauses_without_ack_and_ctrl_c_interrupts() {
    let (s, mut rx) = open_local_terminal(interruptible_shell()).await.unwrap();
    let flood = if cfg!(windows) {
        "$x='line '*200; while($true){$x}\r"
    } else {
        "while :; do echo test line; done\r"
    };
    let ready = if cfg!(windows) {
        "echo ('rea'+'dy')\r"
    } else {
        "echo rea''dy\r"
    };
    s.write(ready.as_bytes()).await.unwrap();
    read_until(&s, &mut rx, "ready").await;
    s.write(flood.as_bytes()).await.unwrap();
    let (mut held, start) = (0, Instant::now());
    let limit = FlowOptions::default().max_unacked;
    while let Ok(Some(out)) = tokio::time::timeout(Duration::from_secs(1), rx.recv()).await {
        if let TerminalOutput::Data(d) = out {
            held += d.len();
        }
        assert!(
            start.elapsed() < Duration::from_secs(60),
            "did not fill up: {held}"
        );
    }
    println!(
        "local: paused at {held} bytes after {:.1?}",
        start.elapsed() - Duration::from_secs(1)
    );
    assert!(
        held >= limit && held < limit + 64 * 1024,
        "stopped at {held}"
    );
    s.write(b"\x03").await.unwrap();
    s.ack(held);
    // Ctrl+C empties the pending input: wait for the prompt before typing.
    read_until(&s, &mut rx, if cfg!(windows) { "PS " } else { "$ " }).await;
    s.write(b"exit 9\r").await.unwrap();
    let code = within(30, "exit", async {
        loop {
            match rx.recv().await {
                Some(TerminalOutput::Data(d)) => s.ack(d.len()),
                Some(TerminalOutput::Event(TerminalEvent::Exit { code })) => break code,
                Some(_) => {}
                None => panic!("no Exit"),
            }
        }
    })
    .await;
    assert_eq!(code, Some(9));
}

/// Closing with the output paused must neither hang the pseudoconsole nor leave the shell alive.
#[tokio::test]
async fn closing_while_paused_ends_the_threads() {
    let (s, mut rx) = open_local_terminal(shell()).await.unwrap();
    s.write(b"echo ready\r").await.unwrap();
    read_until(&s, &mut rx, "ready").await;
    s.write(if cfg!(windows) {
        b"for /L %i in (1,1,100000000) do @echo filling the queue\r" as &[u8]
    } else {
        b"while :; do echo filling; done\r"
    })
    .await
    .unwrap();
    tokio::time::sleep(Duration::from_secs(1)).await;
    s.close();
    within(10, "end", async { while rx.recv().await.is_some() {} }).await;
}

/// What runs inside the shell must die too, not just the shell.
#[tokio::test]
async fn closing_kills_the_running_command() {
    let unique = 300_000 + std::process::id();
    let (command, list) = if cfg!(windows) {
        let list = "Get-CimInstance Win32_Process -Filter \"Name='PING.EXE'\" | % CommandLine";
        (
            format!("ping -n {unique} 127.0.0.1\r"),
            vec!["powershell.exe", "-NoProfile", "-Command", list],
        )
    } else {
        (format!("sleep {unique}\r"), vec!["ps", "-eo", "args"])
    };
    let running = || {
        let out = std::process::Command::new(list[0])
            .args(&list[1..])
            .output()
            .unwrap();
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .any(|l| l.contains(&unique.to_string()) && !l.contains("local_terminal"))
    };
    let (s, mut rx) = open_local_terminal(shell()).await.unwrap();
    s.write(b"echo ready\r").await.unwrap();
    read_until(&s, &mut rx, "ready").await;
    s.write(command.as_bytes()).await.unwrap();
    within(20, "command started", async {
        while !running() {
            if let Ok(Some(TerminalOutput::Data(d))) =
                tokio::time::timeout(Duration::from_millis(100), rx.recv()).await
            {
                s.ack(d.len());
            }
        }
    })
    .await;
    s.close();
    within(20, "command ended", async {
        while running() {
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    })
    .await;
}

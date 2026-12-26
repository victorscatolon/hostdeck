//! Against the BusyBox telnetd of `docker/compose.yml`.
// The helper functions stay outside `#[test]`, where clippy does not apply the exception for tests.
#![allow(clippy::unwrap_used, clippy::panic)]
mod common;
use common::*;
use portopus_core::ssh::{BoxStream, SshChannels, TerminalEvent, TerminalSize};
use portopus_ssh::*;
use std::time::Duration;

async fn session(stream: BoxStream) {
    let size = TerminalSize { cols: 91, rows: 33 };
    let (s, mut rx) = open_telnet_terminal(stream, size, FlowOptions::default());
    read_until(&s, &mut rx, "login:").await;
    s.write(b"deck\r").await.unwrap();
    read_until(&s, &mut rx, "assword:").await;
    s.write(PASSWORD.as_bytes()).await.unwrap();
    s.write(b"\r").await.unwrap();
    let output = read_until(&s, &mut rx, "$ ").await;
    assert!(!output.contains(PASSWORD), "the password was shown");
    s.write(b"stty size; echo si''ze\r").await.unwrap();
    let output = read_until(&s, &mut rx, "\nsize").await;
    assert!(output.contains("33 91"), "{output}");
    s.resize(TerminalSize {
        cols: 120,
        rows: 40,
    });
    tokio::time::sleep(Duration::from_millis(300)).await;
    s.write(b"stty size; seq 1 20000; echo fi''m\r")
        .await
        .unwrap();
    let output = read_until(&s, &mut rx, "fim").await;
    assert!(output.contains("40 120"));
    assert!(output.contains("\r\n19999\r\n20000\r\n"));
    s.write(b"exit\r").await.unwrap();
    let end = within(10, "end", async {
        loop {
            match rx.recv().await {
                Some(TerminalOutput::Data(d)) => s.ack(d.len()),
                Some(TerminalOutput::Event(e)) => break e,
                None => panic!("ended without an event"),
            }
        }
    })
    .await;
    assert!(matches!(end, TerminalEvent::Exit { code: None }), "{end:?}");
}

#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn direct() {
    let stream = dial("127.0.0.1", 42023, Duration::from_secs(10))
        .await
        .unwrap();
    session(Box::new(stream)).await;
}

#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn through_an_ssh_host() {
    let (m, _) = manager();
    let c = connect(&m, target(PORT, password())).await.unwrap();
    session(c.open_tcp("telnetd", 23).await.unwrap()).await;
}

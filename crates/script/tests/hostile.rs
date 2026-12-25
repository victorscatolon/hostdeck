//! Scripts that try to stop the app, or that fail in every way.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod common;
use common::*;
use hostdeck_core::api::*;
use hostdeck_script::*;
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;

/// Runs a bad script with short limits, and then a good one in the same session.
async fn survives(source: &str, limits: Limits) -> ScriptOutcome {
    let bridge = FakeBridge::default();
    let cancel = CancellationToken::new();
    let mut session = host().session();
    let started = Instant::now();
    let out = session.run(&pre(source), &bridge, &limits, &cancel).await;
    let took = started.elapsed();
    assert!(took < Duration::from_secs(25), "{took:?}");
    let good = session
        .run(
            &post("pm.test('still here', () => pm.response.to.be.ok)"),
            &bridge,
            &common::limits(),
            &cancel,
        )
        .await;
    passed(&good);
    out
}
fn short() -> Limits {
    Limits {
        time: Duration::from_secs(1),
        ..Limits::default()
    }
}
fn message(out: &ScriptOutcome) -> &str {
    &out.error.as_ref().expect("no error").message
}

#[tokio::test]
async fn endless_loops_end_with_what_came_before() {
    for source in [
        "pm.test('before', () => {}); while (true) {}",
        "pm.test('before', () => {}); for (;;) { try { while (true) {} } catch (e) {} finally { continue; } }",
        "pm.test('before', () => {}); (async function f() { for (;;) await null; })()",
        "pm.test('before', () => {}); function f() { Promise.resolve().then(f); } f();",
        "pm.test('before', () => {}); setInterval(() => {}, 5);",
        "pm.test('before', () => {}); setTimeout(() => { for (;;); }, 1);",
        "pm.test('before', () => {}); /^(a+)+$/.test('a'.repeat(60) + 'b');",
        "pm.test('before', () => {}); [1, 2].sort(() => { for (;;); });",
    ] {
        let out = survives(source, short()).await;
        assert_eq!(
            message(&out),
            "the script took longer than allowed (1 s)",
            "{source}"
        );
        assert_eq!(tests(&out), ["before: ok"], "{source}");
    }
}

#[tokio::test]
async fn native_code_that_never_asks_is_killed_from_outside() {
    let source = "await crypto.subtle.deriveBits({ name: 'PBKDF2', hash: 'SHA-512', salt: new Uint8Array(8), iterations: 4e9 },
        await crypto.subtle.importKey('raw', new Uint8Array(4), 'PBKDF2', false, ['deriveBits']), 512);";
    let out = survives(source, short()).await;
    assert_eq!(message(&out), "the script took longer than allowed (1 s)");
}

#[tokio::test]
async fn memory_bombs_end_the_process_only() {
    let limits = Limits {
        memory: 64 << 20,
        ..common::limits()
    };
    for source in [
        "const a = []; for (;;) a.push(new Array(1000).fill(1));",
        "let s = 'x'; for (;;) s += s + 'y';",
        "const a = []; for (;;) a.push(new Uint8Array(1 << 20));",
        "const m = new Map(); for (let i = 0; ; i++) m.set('key' + i, { i });",
        "await Promise.all(Array.from({ length: 1e9 }, () => new Promise(() => {})));",
    ] {
        let out = survives(source, limits).await;
        let text = message(&out);
        // A string has a limit of its own, below the memory.
        assert!(
            text.contains("more memory than allowed (64 MB)")
                || text.contains("string too long")
                || text.contains("invalid array length"),
            "{source}: {text}"
        );
    }
}

#[tokio::test]
async fn deep_recursion_is_an_ordinary_error() {
    for source in [
        "function f() { return f() + 1; } f();",
        "const o = {}; o.toString = () => `${o}`; String(o);",
        "let a = []; for (let i = 0; i < 1e5; i++) a = [a]; JSON.stringify(a);",
        "let s = '['.repeat(1e6); JSON.parse(s);",
        "eval('('.repeat(1e6));",
        "new RegExp('('.repeat(1e6));",
        "const p = new Proxy({}, { get: (t, k, r) => r[k] }); p.x;",
    ] {
        let out = survives(source, common::limits()).await;
        let text = message(&out);
        assert!(!text.contains("unexpectedly"), "{source}: {text}");
    }
    let out = run(pre("function f() { return f(); } let e; try { f(); } catch (x) { e = x; } pm.test('caught', () => pm.expect(e).to.be.an('error'));")).await;
    passed(&out);
}

#[tokio::test]
async fn output_requests_and_timers_have_limits() {
    let limits = Limits {
        output: 100_000,
        requests: 3,
        timers: 10,
        ..common::limits()
    };
    let out = survives("for (;;) console.log('x'.repeat(1000));", limits).await;
    assert!(
        message(&out).starts_with("the script wrote more than allowed"),
        "{}",
        message(&out)
    );
    assert!(
        out.logs.len() > 50 && out.logs.len() < 101,
        "{}",
        out.logs.len()
    );

    let out = survives("pm.visualizer.set('x'.repeat(200000))", limits).await;
    assert!(message(&out).starts_with("the script wrote more than allowed"));

    let out = survives(
        "for (;;) await pm.sendRequest('https://api.test/a').catch(() => {});",
        limits,
    )
    .await;
    assert_eq!(
        message(&out),
        "the script sent more requests than allowed (3)"
    );
    assert_eq!(out.logs.iter().filter(|l| l.status == Some(200)).count(), 3);

    let out = survives("for (;;) setTimeout(() => {}, 10000);", limits).await;
    assert_eq!(
        message(&out),
        "the script has more timers than allowed (10)"
    );
}

#[tokio::test]
async fn cancelling_ends_a_loop_and_a_wait() {
    for source in [
        "for (;;);",
        "await pm.sendRequest('https://api.test/slow')",
        "await new Promise(r => setTimeout(r, 10000))",
    ] {
        let cancel = CancellationToken::new();
        let bridge = FakeBridge {
            delay: Duration::from_secs(60),
            cancel: Some(cancel.clone()),
            ..FakeBridge::default()
        };
        let mut session = host().session();
        let started = Instant::now();
        let source = format!("console.log('begin'); await pm.vault.get('x'); {source}");
        let out = session
            .run(&pre(&source), &bridge, &common::limits(), &cancel)
            .await;
        assert!(started.elapsed() < Duration::from_secs(30));
        assert_eq!(message(&out), "the script was cancelled");
        assert_eq!(logs(&out), ["begin"]);
        let out = session
            .run(
                &pre("pm.test('again', () => {})"),
                &FakeBridge::default(),
                &common::limits(),
                &CancellationToken::new(),
            )
            .await;
        passed(&out);
    }
}

#[tokio::test]
async fn waiting_for_the_app_does_not_count_as_time() {
    let bridge = FakeBridge {
        delay: Duration::from_millis(1500),
        secrets: [((ApiScope::Environment, "token".to_owned()), "s".to_owned())].into(),
        ..FakeBridge::default()
    };
    let source = "
        const all = [1, 2].map((i) => pm.sendRequest('https://api.test/' + i));
        await Promise.all(all);
        const token = pm.environment.get('token');
        pm.test('waited', () => pm.expect(token).to.equal('s'));";
    let out = host()
        .session()
        .run(&pre(source), &bridge, &short(), &CancellationToken::new())
        .await;
    passed(&out);
}

#[tokio::test]
async fn tampering_only_breaks_the_script_that_does_it() {
    for source in [
        "Array.prototype.push = () => { throw 1; }; pm.test('x', () => pm.expect(1).to.equal(2));",
        "Object.prototype.toJSON = () => ({ test: { name: 'forged', status: 'passed' } }); pm.test('x', () => {});",
        "JSON.stringify = () => 'junk'; Promise.prototype.then = () => {}; pm.test('x', () => {});",
        "Map.prototype.get = () => ({}); setTimeout(() => {}, 1); pm.sendRequest('https://a.test');",
        "globalThis.pm = null; globalThis.console = null; delete globalThis.Promise;",
        "Object.freeze(Object.prototype); Object.freeze(Array.prototype); pm.test('x', () => {});",
        "Function.prototype.call = () => { throw 1; }; Function.prototype.apply = null; setTimeout(() => {}, 1);",
        "Object.defineProperty(Error.prototype, 'message', { get() { throw 1; } }); throw new Error('x');",
        "throw { get name() { throw 1; }, get message() { for (;;); }, get stack() { throw 2; } };",
        "throw new Proxy(new Error('x'), { get() { throw 3; } });",
        "Object.defineProperty(globalThis, 'tests', { get() { throw 1; } });",
    ] {
        survives(source, short()).await;
    }
    // Each script has an engine of its own.
    let mut session = host().session();
    let (bridge, cancel) = (FakeBridge::default(), CancellationToken::new());
    session
        .run(
            &pre("globalThis.leak = 1; Array.prototype.map = null; pm.leak = 2"),
            &bridge,
            &common::limits(),
            &cancel,
        )
        .await;
    let source = "pm.test('clean', () => { pm.expect(typeof leak).to.equal('undefined'); pm.expect([1].map(String)).to.eql(['1']); });";
    passed(
        &session
            .run(&pre(source), &bridge, &common::limits(), &cancel)
            .await,
    );
}

#[tokio::test]
async fn there_is_no_way_out() {
    let source = r#"
        const names = new Set(["process", "fetch", "XMLHttpRequest", "WebSocket", "std", "os", "bjs", "Deno", "Bun", "native", "print", "scriptArgs"]);
        const found = [...names].filter((n) => n in globalThis);
        pm.test("globals", () => pm.expect(found).to.eql([]));
        for (const name of ["fs", "child_process", "net", "http", "os", "std", "../boot", "hostdeck:native", "hostdeck:host", "pm", "boot"]) {
            pm.test(name, () => pm.expect(() => require(name)).to.throw(/Cannot find module/));
        }
        let imported;
        try { await import("std"); } catch (e) { imported = String(e); }
        pm.test("import", () => pm.expect(imported).to.be.a("string"));
    "#;
    passed(&run(pre(source)).await);
}

#[tokio::test]
async fn a_program_that_is_not_ours_gives_a_clear_error() {
    let host = ScriptHost::new("does-not-exist.exe".into());
    let out = host
        .session()
        .run(
            &pre("1"),
            &FakeBridge::default(),
            &common::limits(),
            &CancellationToken::new(),
        )
        .await;
    assert!(out.error.is_some());
    // It ends at once, and never says that it is ready.
    let other = ScriptHost::new(
        if cfg!(windows) {
            "C:/Windows/System32/whoami.exe"
        } else {
            "/usr/bin/true"
        }
        .into(),
    );
    let out = other
        .session()
        .run(
            &pre("1"),
            &FakeBridge::default(),
            &common::limits(),
            &CancellationToken::new(),
        )
        .await;
    assert_eq!(message(&out), "the script process did not start");
}

#[tokio::test]
async fn an_empty_script_starts_nothing() {
    let host = ScriptHost::new("does-not-exist.exe".into());
    let out = host
        .session()
        .run(
            &pre("  \n "),
            &FakeBridge::default(),
            &common::limits(),
            &CancellationToken::new(),
        )
        .await;
    assert!(out.error.is_none());
    assert_eq!(out.request, pre("").request);
}

#[tokio::test]
async fn large_responses_reach_the_script() {
    let text = "ç".repeat(5 << 20);
    let mut big = post(
        "pm.test('size', () => { pm.expect(pm.response.text().length).to.equal(5242880); pm.expect(pm.response.responseSize).to.equal(10485760); })",
    );
    let response = big.response.as_mut().unwrap();
    response.body = text.into_bytes();
    response.headers = vec![header("Content-Type", "text/plain")];
    passed(&run(big.clone()).await);

    big.response.as_mut().unwrap().body = vec![b'x'; (64 << 20) + 1];
    let out = run(big).await;
    assert_eq!(
        message(&out),
        "the response is too large for a script (over 64 MB)"
    );
}

/// The input of the process closes when the app ends, whatever way it ends.
#[test]
fn the_process_ends_with_the_app_even_in_a_loop() {
    use std::io::Write;
    use std::process::{Command, Stdio};
    let mut child = Command::new(env!("CARGO_BIN_EXE_hostdeck-script-host"))
        .arg(ARGUMENT)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let run = serde_json::json!({ "Run": {
        "stage": "preRequest", "origin": "", "source": "for (;;);", "request": ScriptRequest::default(), "response": null,
        "variables": [], "data": {}, "info": ScriptInfo::default(),
        "limits": { "time_ms": 60_000, "memory": 1 << 28, "output": 1000, "requests": 1, "timers": 1 },
    }})
    .to_string();
    let mut input = child.stdin.take().unwrap();
    input
        .write_all(&u32::try_from(run.len()).unwrap().to_le_bytes())
        .unwrap();
    input.write_all(run.as_bytes()).unwrap();
    input.flush().unwrap();
    std::thread::sleep(Duration::from_secs(1));
    assert!(child.try_wait().unwrap().is_none());
    drop(input);
    let closed = Instant::now();
    while child.try_wait().unwrap().is_none() {
        assert!(closed.elapsed() < Duration::from_secs(3));
        std::thread::sleep(Duration::from_millis(20));
    }
}

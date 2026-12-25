//! What the generated code sends. The ignored test runs it for real and says what it left out:
//!
//! `HOSTDECK_CODEGEN=folder cargo test -p hostdeck-formats --test codegen -- --ignored --nocapture`
//!
//! In the folder:
//! - `py`: venv with requests, httpx and httpie; `js`: axios; `dart`: http and http_parser; `php`: guzzle
//! - `dotnet/sdk`: the .NET SDK (or `dotnet` in the PATH)
//! - `kotlin/kotlinc`: the compiler; `kotlin/lib`: `okhttp-jvm` and `okio-jvm`
//! - `swift/usr`: the toolchain for the Linux in use
//!
//! Other variables: `ONLY=go,rust` chooses targets; `HOSTDECK_PHP` is the program; `HOSTDECK_WSL` is the
//! WSL distribution where curl, wget, Swift and the containers run; with `HOSTDECK_DOCKER=1`, Go, Ruby
//! and Rust run in containers called `hostdeck-codegen-*`.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use hostdeck_formats::codegen::{
    CodeBody, CodePart, CodePartContent, CodeRequest, generate, targets,
};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

const HOSTILE: &str = "it's \"q\" $HOME ${x} $(id) `id` %PATH% %41 \\ \\n \\\\\" #{x} \\(x) {{v}} <!-- */ \
    ''' \"\"\" é 日本 🚀 ’x‘ “y” \t| a & b; c > d ^ ! ~ * ? [1] @f \\";

fn pair(a: &str, b: &str) -> (String, String) {
    (a.into(), b.into())
}

fn cases(url: &str, folder: &Path) -> Vec<(&'static str, CodeRequest)> {
    let file = folder.join("a b é$x 'q'.bin");
    std::fs::write(&file, [0u8, 255, 13, 10, 65, 26, 128]).unwrap();
    let file = file.to_string_lossy().replace('\\', "/");
    let request = |method: &str, path: &str, headers: &[(&str, &str)], body| CodeRequest {
        method: method.into(),
        url: format!("{url}{path}"),
        headers: headers.iter().map(|h| pair(h.0, h.1)).collect(),
        body,
    };
    let simple = folder.join("it's 100% $x & y.bin");
    std::fs::write(&simple, "\0a\r\n").unwrap();
    let simple = simple.to_string_lossy().replace('\\', "/");
    let ascii: String = HOSTILE
        .chars()
        .filter(char::is_ascii)
        .collect::<String>()
        .replace('\t', " ");
    let json = ("Content-Type", "application/json");
    vec![
        (
            "get",
            request(
                "GET",
                "/a b?q=\"$HOME\"&r=%PATH%&s=é&t=[1]{2}&u='`id`",
                &[("X-Hostile", &ascii), ("Accept", "*/*")],
                CodeBody::None,
            ),
        ),
        (
            "empty header",
            request(
                "GET",
                "/",
                &[("X-Empty", ""), ("X-After", "1")],
                CodeBody::None,
            ),
        ),
        (
            "repeated header",
            request(
                "GET",
                "/",
                &[("X-Twice", "1"), ("X-Twice", "2")],
                CodeBody::None,
            ),
        ),
        ("delete", request("DELETE", "/x", &[], CodeBody::None)),
        (
            "post without body",
            request("POST", "/x", &[], CodeBody::None),
        ),
        (
            "own method",
            request("PURGE", "/x", &[json], CodeBody::Text("{}".into())),
        ),
        (
            "text",
            request("POST", "/x", &[json], CodeBody::Text(HOSTILE.into())),
        ),
        (
            "lines",
            request(
                "PUT",
                "/x",
                &[("Content-Type", "text/plain; charset=utf-8")],
                CodeBody::Text(format!("{HOSTILE}\n\n  é\"\n%PATH%\n")),
            ),
        ),
        (
            "json",
            request(
                "POST",
                "/x",
                &[json],
                CodeBody::Text("{\n  \"a\": \"é 🚀 \\\\ \\\" %PATH% ^& $x\"\n}".into()),
            ),
        ),
        (
            "ascii",
            request(
                "POST",
                "/x",
                &[json],
                CodeBody::Text(format!("{ascii}\n\n  %PATH%\"\n")),
            ),
        ),
        (
            "text with @",
            request("PATCH", "/x", &[json], CodeBody::Text("@a.txt".into())),
        ),
        (
            "empty text",
            request("POST", "/x", &[json], CodeBody::Text(String::new())),
        ),
        (
            "no type",
            request("POST", "/x", &[], CodeBody::Text("<a/>".into())),
        ),
        (
            "form",
            request(
                "POST",
                "/x",
                &[],
                CodeBody::UrlEncoded(vec![
                    pair("a", HOSTILE),
                    pair("a", "2\n3"),
                    pair("b[c]=&é", "@x"),
                    pair("e", ""),
                ]),
            ),
        ),
        (
            "multipart",
            request(
                "POST",
                "/x",
                &[("X-A", "1")],
                CodeBody::Multipart(vec![
                    CodePart {
                        name: "a".into(),
                        content_type: None,
                        content: CodePartContent::Text(HOSTILE.into()),
                    },
                    CodePart {
                        name: "né \"$x\" %41".into(),
                        content_type: None,
                        content: CodePartContent::Text("@x\ny".into()),
                    },
                    CodePart {
                        name: "j".into(),
                        content_type: Some("application/json".into()),
                        content: CodePartContent::Text("{\"a\": \"\\\\ ;type=x\"}".into()),
                    },
                ]),
            ),
        ),
        (
            "multipart file",
            request(
                "POST",
                "/x",
                &[],
                CodeBody::Multipart(vec![
                    CodePart {
                        name: "f".into(),
                        content_type: Some("image/png".into()),
                        content: CodePartContent::File(file.clone()),
                    },
                    CodePart {
                        name: "g".into(),
                        content_type: None,
                        content: CodePartContent::Text("2".into()),
                    },
                ]),
            ),
        ),
        (
            "simple files",
            request(
                "POST",
                "/x",
                &[],
                CodeBody::Multipart(vec![CodePart {
                    name: "f".into(),
                    content_type: None,
                    content: CodePartContent::File(simple.clone()),
                }]),
            ),
        ),
        (
            "simple file",
            request("PUT", "/x", &[json], CodeBody::File(simple)),
        ),
        (
            "file",
            request(
                "PUT",
                "/x",
                &[("Content-Type", "application/octet-stream")],
                CodeBody::File(file),
            ),
        ),
    ]
}

#[derive(Debug)]
struct Arrived {
    line: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Arrived {
    fn all(&self, name: &str) -> Vec<String> {
        let found = self
            .headers
            .iter()
            .filter(|h| h.0.eq_ignore_ascii_case(name));
        found.map(|h| h.1.clone()).collect()
    }
}

fn serve() -> (String, mpsc::Receiver<Arrived>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let (send, receive) = mpsc::channel();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let send = send.clone();
            std::thread::spawn(move || {
                stream
                    .set_read_timeout(Some(Duration::from_secs(20)))
                    .unwrap();
                if let Some(arrived) = receive_one(&stream) {
                    let _ = send.send(arrived);
                    let _ = (&stream).write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok",
                    );
                }
            });
        }
    });
    (url, receive)
}

fn receive_one(stream: &std::net::TcpStream) -> Option<Arrived> {
    let mut reader = BufReader::new(stream);
    let line = |reader: &mut BufReader<_>| {
        let mut raw = Vec::new();
        reader.read_until(b'\n', &mut raw).ok()?;
        Some(
            String::from_utf8_lossy(&raw)
                .trim_end_matches(['\r', '\n'])
                .to_owned(),
        )
    };
    let first = line(&mut reader).filter(|l| !l.is_empty())?;
    let mut headers = Vec::new();
    loop {
        let text = line(&mut reader)?;
        match text.split_once(':') {
            Some((name, value)) => headers.push(pair(name, value.trim())),
            None => break,
        }
    }
    let mut out = Arrived {
        line: first,
        headers,
        body: Vec::new(),
    };
    if out.all("expect").iter().any(|e| e == "100-continue") {
        (&*stream)
            .write_all(b"HTTP/1.1 100 Continue\r\n\r\n")
            .ok()?;
    }
    if let Some(length) = out.all("content-length").first() {
        out.body = vec![0; length.parse().ok()?];
        reader.read_exact(&mut out.body).ok()?;
    } else if out.all("transfer-encoding") == ["chunked"] {
        loop {
            let size = usize::from_str_radix(&line(&mut reader)?, 16).ok()?;
            let mut chunk = vec![0; size + 2];
            reader.read_exact(&mut chunk).ok()?;
            out.body.extend(&chunk[..size]);
            if size == 0 {
                break;
            }
        }
    }
    Some(out)
}

/// Name, file name, type and content of each part.
type Part = (String, Option<String>, Option<String>, Vec<u8>);

fn split(body: &[u8], boundary: &str) -> Vec<Part> {
    let find = |text: &[u8], what: &[u8]| text.windows(what.len()).position(|w| w == what);
    let mark = format!("--{boundary}");
    let mut out = Vec::new();
    let mut rest = &body[find(body, mark.as_bytes()).unwrap() + mark.len()..];
    while let Some(end) = find(rest, format!("\r\n{mark}").as_bytes()) {
        let part = &rest[..end];
        rest = &rest[end + 2 + mark.len()..];
        let Some(gap) = find(part, b"\r\n\r\n") else {
            continue;
        };
        let head = String::from_utf8_lossy(&part[..gap]).into_owned();
        let mut item: Part = (String::new(), None, None, part[gap + 4..].to_vec());
        for line in head.lines() {
            let (name, value) = line.split_once(':').unwrap_or(("", ""));
            if name.eq_ignore_ascii_case("content-type") {
                item.2 = Some(value.trim().into());
            } else if name.eq_ignore_ascii_case("content-disposition") {
                item.0 = parameter(value, "name").unwrap_or_default();
                item.1 = parameter(value, "filename");
            }
        }
        out.push(item);
    }
    out
}

/// In any of the ways in which the libraries write what does not fit between quotes.
fn parameter(value: &str, name: &str) -> Option<String> {
    if let Some((_, rest)) = value.split_once(&format!("{name}*=utf-8''")) {
        return Some(unescape(rest.split(';').next()?));
    }
    let rest = value.split_once(&format!("; {name}="))?.1;
    let Some(rest) = rest.strip_prefix('"') else {
        return Some(rest.split(';').next()?.to_owned());
    };
    let mut out = String::new();
    let mut chars = rest.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => break,
            '\\' => out.extend(chars.next()),
            c => out.push(c),
        }
    }
    Some(out.replace("%22", "\""))
}

fn unescape(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        let hex = bytes
            .get(at + 1..at + 3)
            .and_then(|h| std::str::from_utf8(h).ok());
        match (bytes[at], hex.and_then(|h| u8::from_str_radix(h, 16).ok())) {
            (b'%', Some(byte)) => {
                out.push(byte);
                at += 2;
            }
            (b'+', _) => out.push(b' '),
            (byte, _) => out.push(byte),
        }
        at += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn differences(sent: &CodeRequest, got: &Arrived) -> Vec<String> {
    let mut out = Vec::new();
    let mut check = |what: &str, expected: String, arrived: String| {
        if expected != arrived {
            out.push(format!(
                "{what}\n    expected {expected}\n    arrived  {arrived}"
            ));
        }
    };
    let mut line = got.line.split(' ');
    check(
        "method",
        sent.method.clone(),
        line.next().unwrap_or_default().into(),
    );
    let path = sent.url.splitn(4, '/').nth(3).unwrap_or_default();
    // `%41` stays `%41` or is the same letter: what matters is what is read from it.
    let read = |text: &str| text.split('&').map(unescape).collect::<Vec<_>>().join("&");
    check(
        "address",
        format!("/{}", read(path)),
        read(line.next().unwrap_or_default()),
    );
    for (name, _) in &sent.headers {
        let of = |list: Vec<String>| list.join(", ");
        let mine = sent
            .headers
            .iter()
            .filter(|h| &h.0 == name)
            .map(|h| h.1.clone())
            .collect();
        check(name, of(mine), of(got.all(name)));
    }
    let text = |body: &[u8]| format!("{:?}", String::from_utf8_lossy(body));
    match &sent.body {
        CodeBody::None => check("body", "\"\"".into(), text(&got.body)),
        CodeBody::Text(t) => {
            // JSON may arrive with other escapes.
            let json = |b: &[u8]| serde_json::from_slice::<serde_json::Value>(b).ok();
            if json(t.as_bytes()).is_none() || json(t.as_bytes()) != json(&got.body) {
                check("body", text(t.as_bytes()), text(&got.body));
            }
        }
        CodeBody::File(path) => check(
            "body",
            format!("{:?}", std::fs::read(path).unwrap()),
            format!("{:?}", got.body),
        ),
        CodeBody::UrlEncoded(fields) => {
            let body = String::from_utf8_lossy(&got.body);
            let read: Vec<_> = body
                .split('&')
                .map(|f| f.split_once('=').unwrap_or((f, "")))
                .map(|(a, b)| (unescape(a), unescape(b)))
                .collect();
            check("form", format!("{fields:?}"), format!("{read:?}"));
            check(
                "type",
                "application/x-www-form-urlencoded".into(),
                got.all("content-type").join(", "),
            );
        }
        CodeBody::Multipart(parts) => {
            let kind = got.all("content-type").join(", ");
            let boundary = kind
                .split_once("boundary=")
                .map(|b| b.1.trim_matches('"').to_owned());
            let read = boundary.map(|b| split(&got.body, &b)).unwrap_or_default();
            let expected: Vec<Part> = parts
                .iter()
                .map(|p| match &p.content {
                    CodePartContent::Text(t) => (
                        p.name.clone(),
                        None,
                        p.content_type.clone(),
                        t.clone().into_bytes(),
                    ),
                    CodePartContent::File(f) => (
                        p.name.clone(),
                        Some(f.rsplit('/').next().unwrap().to_owned()),
                        p.content_type.clone(),
                        std::fs::read(f).unwrap(),
                    ),
                })
                .collect();
            check(
                "number of parts",
                expected.len().to_string(),
                read.len().to_string(),
            );
            for (e, r) in expected.iter().zip(&read) {
                // Some libraries say the type even when nobody asked.
                let kind = if e.2.is_some() { r.2.clone() } else { None };
                // JavaScript and PHP have no way to give a type to a text without a file name.
                let mut r = r.clone();
                r.1 =
                    r.1.filter(|f| e.1.is_some() || !["blob", ""].contains(&f.as_str()));
                // And it writes the line breaks of a form as the standard says.
                if e.1.is_none()
                    && String::from_utf8_lossy(&e.3)
                        .replace('\n', "\r\n")
                        .as_bytes()
                        == r.3
                {
                    r.3 = e.3.clone();
                }
                let r = &r;
                let show = |p: &Part, kind| format!("{:?} {:?} {kind:?} {}", p.0, p.1, text(&p.3));
                check("part", show(e, e.2.clone()), show(r, kind));
            }
        }
    }
    if matches!(sent.body, CodeBody::Text(_)) && !sent.headers.iter().any(|h| h.0 == "Content-Type")
    {
        check(
            "type nobody asked for",
            String::new(),
            got.all("content-type")
                .join(", ")
                .replace("application/octet-stream", ""),
        );
    }
    out
}

/// Runs a script inside WSL, whose network is another one: receives the request there and prints it.
const CAPTURE: &str = r#"
import base64, re, socket, subprocess, sys
port, script = int(sys.argv[1]), sys.argv[2]
server = socket.socket()
server.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
server.bind(("127.0.0.1", port))
server.listen()
server.settimeout(1)
child = subprocess.Popen(["bash", script], stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
client = None
while client is None:
    # Compiling may take long; after the program ends, nothing else comes.
    ended = child.poll() is not None
    try:
        client, _ = server.accept()
    except TimeoutError:
        if ended:
            break
if client:
    client.settimeout(20)
    data = b""
    while b"\r\n\r\n" not in data:
        data += client.recv(65536)
    head, body = data.split(b"\r\n\r\n", 1)
    if b"100-continue" in head:
        client.sendall(b"HTTP/1.1 100 Continue\r\n\r\n")
    size = re.search(rb"(?i)content-length: *(\d+)", head)
    chunked = re.search(rb"(?i)transfer-encoding: *chunked", head)
    while len(body) < (int(size[1]) if size else 0) or chunked and not body.endswith(b"0\r\n\r\n"):
        body += client.recv(65536)
    client.sendall(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok")
    client.close()
    print("REQUEST " + base64.b16encode(head + b"\r\n\r\n" + body).decode())
print(child.communicate()[0].decode())
"#;

const CSPROJ: &str = r#"<Project Sdk="Microsoft.NET.Sdk">
  <PropertyGroup>
    <OutputType>Exe</OutputType>
    <TargetFramework>net10.0</TargetFramework>
    <ImplicitUsings>enable</ImplicitUsings>
    <Nullable>enable</Nullable>
  </PropertyGroup>
</Project>
"#;

const CARGO_TOML: &str = r#"[package]
name = "check"
edition = "2024"

[dependencies]
reqwest = { version = "0.13", features = ["blocking", "multipart"] }

[workspace]
"#;

/// Sends the text of a request.
fn send(raw: &[u8], url: &str) {
    let mut stream = std::net::TcpStream::connect(url.trim_start_matches("http://")).unwrap();
    stream.write_all(raw).unwrap();
    stream.read_to_end(&mut Vec::new()).unwrap();
}

/// Gives our server what arrived inside WSL.
fn forward(output: &str, url: &str) {
    let Some(line) = output.lines().find_map(|l| l.strip_prefix("REQUEST ")) else {
        return;
    };
    let line = line.trim();
    let hex = (0..line.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&line[i..i + 2], 16).unwrap());
    send(&hex.collect::<Vec<u8>>(), url);
}

/// The program and, if it reads the code from the input, the text for it. `None` if not installed.
fn command(target: &str, code: &str, tools: &Path, url: &str) -> Option<(Command, Option<String>)> {
    let write = |folder: &str, name: &str, text: &str| -> PathBuf {
        let path = tools.join(folder);
        std::fs::create_dir_all(&path).unwrap();
        std::fs::write(path.join(name), text).unwrap();
        path.join(name)
    };
    let run = |program: &Path, args: &[&str], file: PathBuf| {
        let mut command = Command::new(program);
        command
            .args(args)
            .arg(&file)
            .current_dir(file.parent().unwrap());
        Some((command, None))
    };
    let bash = || {
        let git = Path::new("C:/Program Files/Git/bin/bash.exe");
        if git.exists() {
            git.to_owned()
        } else {
            "bash".into()
        }
    };
    let bin = if cfg!(windows) {
        "py/Scripts"
    } else {
        "py/bin"
    };
    let python = tools.join(bin).join(if cfg!(windows) {
        "python.exe"
    } else {
        "python"
    });
    let php = std::env::var("HOSTDECK_PHP").unwrap_or_else(|_| "php".into());
    let wsl = std::env::var("HOSTDECK_WSL").ok();
    let inside = |path: &str| path.replace('\\', "/").replace("C:/", "/mnt/c/");
    // A script in Linux: here or inside WSL.
    let linux = |script: &str| {
        let file = write("run", "a.sh", script);
        let Some(distribution) = &wsl else {
            return if cfg!(unix) {
                run(Path::new("bash"), &[], file)
            } else {
                None
            };
        };
        let capture = write("run", "capture.py", CAPTURE);
        let mut command = Command::new("wsl");
        command
            .args(["-d", distribution, "--", "python3"])
            .arg(inside(&capture.to_string_lossy()))
            .arg(url.rsplit(':').next().unwrap())
            .arg(inside(&file.to_string_lossy()));
        Some((command, None))
    };
    let root = match &wsl {
        Some(_) => inside(&tools.to_string_lossy()),
        None => tools.to_string_lossy().into_owned(),
    };
    let native = match &wsl {
        Some(_) => code.replace("C:/", "/mnt/c/"),
        None => code.to_owned(),
    };
    // The folder has the same path inside the container, so that the files are found.
    let container = |image: &str, variables: &str, run: &str| {
        std::env::var_os("HOSTDECK_DOCKER")?;
        linux(&format!(
            "docker run --rm --name hostdeck-codegen-{target} --network host -v '{root}:{root}' \\\n  \
             -w '{root}/{target}' {variables} {image} {run}\n"
        ))
    };
    let mut found = match target {
        "curl" | "wget" if wsl.is_some() => linux(&native),
        "curl" => run(&bash(), &[], write("run", "a.sh", code)),
        "wget" | "httpie" => {
            let mut out = run(&bash(), &[], write("run", "a.sh", code))?;
            let old = std::env::var_os("PATH").unwrap_or_default();
            let all = std::iter::once(tools.join(bin)).chain(std::env::split_paths(&old));
            out.0.env("PATH", std::env::join_paths(all).unwrap());
            let has = Command::new(bash())
                .args(["-c", "command -v wget"])
                .output()
                .unwrap();
            (target == "httpie" || has.status.success()).then_some(out)
        }
        "curl-cmd" if cfg!(windows) => {
            let root = std::env::var("SystemRoot").unwrap();
            let mut command = Command::new(format!("{root}\\System32\\cmd.exe"));
            command
                .args(["/d", "/q"])
                .env("PATH", format!("{root}\\System32"));
            Some((
                command,
                Some(format!("chcp 65001 >nul\n{code}\n\nexit\n").replace('\n', "\r\n")),
            ))
        }
        "powershell" if cfg!(windows) => {
            let file = write("run", "a.ps1", &format!("\u{feff}{code}"));
            run(
                Path::new("powershell"),
                &["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"],
                file,
            )
        }
        "node" | "javascript-fetch" | "javascript-axios" => {
            run(Path::new("node"), &[], write("js", "a.mjs", code))
        }
        "python-requests" | "python-httpx" => run(&python, &[], write("run", "a.py", code)),
        "php-curl" | "php-guzzle" => run(Path::new(&php), &[], write("php", "a.php", code)),
        "java" => run(
            Path::new("java"),
            &["-Dfile.encoding=UTF-8"],
            write("run", "Main.java", code),
        ),
        "dart" => {
            let program = if cfg!(windows) { "dart.bat" } else { "dart" };
            run(Path::new(program), &["run"], write("dart", "a.dart", code))
        }
        "go" => {
            write("go", "main.go", &native);
            container(
                "golang:1-alpine",
                &format!("-e GOCACHE={root}/go/cache -e CGO_ENABLED=0"),
                "go run main.go",
            )
        }
        "ruby" => {
            write("ruby", "a.rb", &native);
            container("ruby:3-alpine", "", "ruby a.rb")
        }
        "rust" => {
            write("rust", "Cargo.toml", CARGO_TOML);
            write("rust/src", "main.rs", &native);
            let variables = format!(
                "-e CARGO_HOME={root}/rust/home -e CARGO_TARGET_DIR={root}/rust/target -e CARGO_INCREMENTAL=0"
            );
            container("rust:1.99-slim-trixie", &variables, "cargo run -q")
        }
        "swift" if tools.join("swift/usr").exists() => {
            write("swift", "main.swift", &native);
            linux(&format!(
                "cd '{root}/swift' && ./usr/bin/swiftc main.swift -o main && ./main"
            ))
        }
        "csharp" => {
            write("csharp", "check.csproj", CSPROJ);
            let file = write("csharp", "Program.cs", code);
            let sdk = tools.join("dotnet/sdk");
            let own = sdk.join(if cfg!(windows) {
                "dotnet.exe"
            } else {
                "dotnet"
            });
            let mut command = Command::new(if own.exists() { own } else { "dotnet".into() });
            command
                .args(["run", "--project"])
                .arg(file.with_file_name("check.csproj"))
                .env("DOTNET_CLI_HOME", tools.join("dotnet"))
                .env("NUGET_PACKAGES", tools.join("dotnet/packages"))
                .env("DOTNET_CLI_TELEMETRY_OPTOUT", "1")
                .env("DOTNET_NOLOGO", "1");
            Some((command, None))
        }
        "kotlin" if tools.join("kotlin/kotlinc").exists() => {
            let file = write("kotlin", "main.kt", code);
            let folder = tools.join("kotlin");
            let _ = std::fs::remove_dir_all(folder.join("out"));
            let mut path: Vec<_> = std::fs::read_dir(folder.join("lib"))
                .unwrap()
                .map(|e| e.unwrap().path())
                .collect();
            path.push(folder.join("kotlinc/lib/kotlin-stdlib.jar"));
            path.push(folder.join("out"));
            let path = std::env::join_paths(path).unwrap();
            let output = Command::new("java")
                .arg("-cp")
                .arg(folder.join("kotlinc/lib/kotlin-compiler.jar"))
                .args([
                    "org.jetbrains.kotlin.cli.jvm.K2JVMCompiler",
                    "-no-stdlib",
                    "-nowarn",
                    "-cp",
                ])
                .arg(&path)
                .arg("-d")
                .arg(folder.join("out"))
                .arg(file)
                .output()
                .unwrap();
            if !output.status.success() {
                println!("{}", String::from_utf8_lossy(&output.stderr));
            }
            let mut command = Command::new("java");
            command.arg("-cp").arg(path).arg("MainKt");
            Some((command, None))
        }
        _ => None,
    }?;
    // Git Bash rewrites what looks like a path.
    found
        .0
        .env("MSYS2_ARG_CONV_EXCL", "*")
        .env("MSYS_NO_PATHCONV", "1")
        .env("NO_PROXY", "*");
    Some(found)
}

#[test]
#[ignore = "needs the programs of each language"]
fn the_code_sends_the_request() {
    let tools = PathBuf::from(std::env::var("HOSTDECK_CODEGEN").expect("HOSTDECK_CODEGEN"));
    let only = std::env::var("ONLY").unwrap_or_default();
    // Inside the folder, which is the one that the containers see.
    let folder = tempfile::tempdir_in(&tools).unwrap();
    let (url, receive) = serve();
    let cases = cases(&url, folder.path());
    let mut wrong = 0;
    for target in targets() {
        if !only.is_empty() && !only.split(',').any(|o| o == target.id) {
            continue;
        }
        let mut good = 0;
        for (name, request) in &cases {
            let code = match generate(&target.id, request) {
                Ok(code) => code,
                Err(e) => {
                    println!("{} / {name}: refused, {e}", target.id);
                    continue;
                }
            };
            if target.id == "http" {
                // The files are only named.
                if !name.contains("file") {
                    send(code.as_bytes(), &url);
                    let arrived = receive.recv_timeout(Duration::from_secs(5)).unwrap();
                    let problems = differences(request, &arrived);
                    problems
                        .iter()
                        .for_each(|p| println!("http / {name}: WRONG {p}"));
                    wrong += problems.len();
                    good += 1;
                }
                continue;
            }
            let Some((mut command, input)) = command(&target.id, &code, &tools, &url) else {
                println!("{}: NOT RUN, not installed", target.id);
                break;
            };
            let mut child = match command
                .stdin(if input.is_some() {
                    Stdio::piped()
                } else {
                    Stdio::null()
                })
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
            {
                Ok(child) => child,
                Err(e) => {
                    println!("{}: NOT RUN, {e}", target.id);
                    break;
                }
            };
            if let Some(input) = input {
                child
                    .stdin
                    .take()
                    .unwrap()
                    .write_all(input.as_bytes())
                    .unwrap();
            }
            let output = child.wait_with_output().unwrap();
            let shown = format!(
                "{}{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            forward(&shown, &url);
            let arrived: Vec<Arrived> = receive.try_iter().collect();
            let problems = match arrived.as_slice() {
                [one] => differences(request, one),
                list => vec![format!("{} requests arrived", list.len())],
            };
            if problems.is_empty() {
                good += 1;
                continue;
            }
            wrong += 1;
            println!("{} / {name}: WRONG", target.id);
            problems.iter().for_each(|p| println!("  {p}"));
            println!("  output: {}", shown.chars().take(500).collect::<String>());
        }
        println!("{}: {good} right", target.id);
    }
    assert_eq!(wrong, 0);
}

#[test]
fn every_target_takes_every_body() {
    let folder = tempfile::tempdir().unwrap();
    let cases = cases("https://example.com", folder.path());
    for target in targets() {
        for (name, request) in &cases {
            match generate(&target.id, request) {
                Ok(code) => assert!(!code.contains('\0') && code.len() > 20),
                Err(e) => {
                    let known = [
                        ("wget", "multipart file"),
                        ("curl-cmd", "text"),
                        ("curl-cmd", "lines"),
                        ("curl-cmd", "multipart"),
                        ("curl-cmd", "multipart file"),
                        ("curl-cmd", "file"),
                        ("wget", "simple files"),
                    ];
                    assert!(
                        known.contains(&(target.id.as_str(), name)),
                        "{} / {name}: {e}",
                        target.id
                    );
                }
            }
        }
    }
}

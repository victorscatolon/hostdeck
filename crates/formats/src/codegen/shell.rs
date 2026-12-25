//! Command line tools and the request itself.
use super::*;
use quote::{posix, powershell as ps};

pub fn curl_bash(r: &CodeRequest) -> Result<String> {
    Ok(curl(r, posix)?.join(" \\\n  "))
}

/// Outside ASCII, the arguments reach the cURL of Windows in the old code page: the accents would
/// arrive broken. JSON can go without them; for the rest there is PowerShell.
pub fn curl_cmd(r: &CodeRequest) -> Result<String> {
    let mut request = r.clone();
    if let CodeBody::Text(text) = &mut request.body
        && !text.is_ascii()
        && serde_json::from_str::<serde::de::IgnoredAny>(text).is_ok()
    {
        *text = ascii_json(text);
    }
    let body = match &request.body {
        CodeBody::Text(text) | CodeBody::File(text) => text.is_ascii(),
        CodeBody::Multipart(parts) => parts.iter().all(|p| {
            let (CodePartContent::Text(text) | CodePartContent::File(text)) = &p.content;
            p.name.is_ascii() && text.is_ascii()
        }),
        _ => true,
    };
    if !body || request.headers.iter().any(|h| !h.1.is_ascii()) {
        return Err(unsupported(
            "cURL in the Windows Command Prompt cannot send accents here; use PowerShell",
        ));
    }
    let out = curl(&request, quote::cmd)?.join(" ^\n  ");
    // Pasted, a carriage return is the Enter key.
    if out
        .chars()
        .any(|c| c.is_control() && !matches!(c, '\n' | '\t'))
    {
        return Err(unsupported(
            "the Command Prompt cannot take the control characters of the body",
        ));
    }
    Ok(out)
}

/// In valid JSON, what is not ASCII can only be inside a text.
fn ascii_json(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        if c.is_ascii() {
            out.push(c);
            continue;
        }
        for unit in c.encode_utf16(&mut [0; 2]) {
            let _ = write!(out, "\\u{unit:04x}");
        }
    }
    out
}

/// A piece per line.
fn curl(r: &CodeRequest, q: fn(&str) -> String) -> Result<Vec<String>> {
    let mut out = Vec::new();
    let has_body = !matches!(r.body, CodeBody::None);
    let method = match (r.method.as_str(), has_body) {
        ("GET", false) | ("POST", true) => String::new(),
        ("HEAD", false) => "--head ".into(),
        (method, _) => format!("--request {} ", q(method)),
    };
    // Otherwise it would make several addresses out of it.
    let glob = if r.url.contains(['[', ']', '{', '}']) {
        "--globoff "
    } else {
        ""
    };
    out.push(format!("curl {glob}{method}{}", q(&r.url)));
    for (name, value) in &r.headers {
        // With `:` and nothing after it, the header would be removed.
        out.push(match value.is_empty() {
            true => format!("--header {}", q(&format!("{name};"))),
            false => format!("--header {}", q(&format!("{name}: {value}"))),
        });
    }
    if matches!(r.body, CodeBody::Text(_) | CodeBody::File(_)) && r.header("content-type").is_none()
    {
        // It would say that it is a form.
        out.push(format!("--header {}", q("Content-Type:")));
    }
    match &r.body {
        CodeBody::None => {}
        CodeBody::Text(text) => out.push(format!("--data-raw {}", q(text))),
        CodeBody::UrlEncoded(fields) => {
            if fields.is_empty() {
                out.push(format!("--data-raw {}", q("")));
            }
            for (name, value) in fields {
                out.push(match value.is_ascii() && !value.contains('\r') {
                    true => {
                        let field = format!("{}={value}", encode(name));
                        format!("--data-urlencode {}", q(&field))
                    }
                    false => format!(
                        "--data {}",
                        q(&format!("{}={}", encode(name), encode(value)))
                    ),
                });
            }
        }
        CodeBody::Multipart(parts) => {
            for part in parts {
                if part.name.contains('=') {
                    return Err(unsupported("cURL cannot send a field with = in its name"));
                }
                let kind = part.content_type.as_ref();
                let kind = kind.map(|k| format!(";type={k}")).unwrap_or_default();
                let inside = |text: &str| text.replace('\\', "\\\\").replace('"', "\\\"");
                out.push(match &part.content {
                    CodePartContent::Text(text) if kind.is_empty() => {
                        format!("--form-string {}", q(&format!("{}={text}", part.name)))
                    }
                    CodePartContent::Text(text) => {
                        let field = format!("{}=\"{}\"{kind}", part.name, inside(text));
                        format!("--form {}", q(&field))
                    }
                    CodePartContent::File(path) => {
                        let field = format!("{}=@\"{}\"{kind}", part.name, inside(path));
                        format!("--form {}", q(&field))
                    }
                });
            }
        }
        CodeBody::File(path) => out.push(format!("--data-binary {}", q(&format!("@{path}")))),
    }
    Ok(out)
}

/// `HttpClient` and not `Invoke-WebRequest`, which in Windows PowerShell refuses some headers and
/// methods and breaks accents.
pub fn powershell(r: &CodeRequest) -> Result<String> {
    let mut out = String::from("Add-Type -AssemblyName System.Net.Http\n\n");
    out += "$client = New-Object System.Net.Http.HttpClient\n";
    let _ = writeln!(
        out,
        "$request = New-Object System.Net.Http.HttpRequestMessage {}, {}",
        ps(&r.method),
        ps(&r.url)
    );
    match &r.body {
        CodeBody::None => {}
        CodeBody::Text(_) | CodeBody::UrlEncoded(_) => {
            let text = r.text().unwrap_or_default();
            let _ = writeln!(out, "$body = {}", ps(&text));
            out += "$request.Content = New-Object System.Net.Http.ByteArrayContent (,[Text.Encoding]::UTF8.GetBytes($body))\n";
        }
        CodeBody::File(path) => {
            let _ = writeln!(
                out,
                "$request.Content = New-Object System.Net.Http.ByteArrayContent (,[IO.File]::ReadAllBytes({}))",
                ps(path)
            );
        }
        CodeBody::Multipart(parts) => {
            out += "$form = New-Object System.Net.Http.MultipartFormDataContent\n";
            for part in parts {
                match &part.content {
                    CodePartContent::Text(text) => {
                        let _ = writeln!(
                            out,
                            "$part = New-Object System.Net.Http.ByteArrayContent (,[Text.Encoding]::UTF8.GetBytes({}))",
                            ps(text)
                        );
                    }
                    CodePartContent::File(path) => {
                        let _ = writeln!(
                            out,
                            "$part = New-Object System.Net.Http.ByteArrayContent (,[IO.File]::ReadAllBytes({}))",
                            ps(path)
                        );
                    }
                }
                if let Some(kind) = &part.content_type {
                    let _ = writeln!(
                        out,
                        "[void]$part.Headers.TryAddWithoutValidation('Content-Type', {})",
                        ps(kind)
                    );
                }
                let disposition = ps(&disposition(part));
                // By hand: the class leaves the names without quotes and breaks the accents.
                let disposition = match disposition.is_ascii() {
                    true => disposition,
                    // Headers are written in Latin-1: each byte of the UTF-8 becomes a character.
                    false => format!(
                        "[Text.Encoding]::GetEncoding(28591).GetString([Text.Encoding]::UTF8.GetBytes({disposition}))"
                    ),
                };
                let _ = writeln!(
                    out,
                    "[void]$part.Headers.TryAddWithoutValidation('Content-Disposition', {disposition})"
                );
                out += "$form.Add($part)\n";
            }
            out += "$request.Content = $form\n";
        }
    }
    for (name, value) in &r.headers {
        let place = match is(name, "content-type") && !matches!(r.body, CodeBody::None) {
            true => "$request.Content.Headers",
            false => "$request.Headers",
        };
        let _ = writeln!(
            out,
            "[void]{place}.TryAddWithoutValidation({}, {})",
            ps(name),
            ps(value)
        );
    }
    out += "\n$response = $client.SendAsync($request).GetAwaiter().GetResult()\n";
    out += "[int]$response.StatusCode\n$response.Content.ReadAsStringAsync().GetAwaiter().GetResult()\n";
    Ok(out)
}

/// The names as browsers write them.
pub(super) fn disposition(part: &CodePart) -> String {
    let name = |text: &str| {
        text.replace('"', "%22")
            .replace('\r', "%0D")
            .replace('\n', "%0A")
    };
    match &part.content {
        CodePartContent::Text(_) => format!("form-data; name=\"{}\"", name(&part.name)),
        CodePartContent::File(path) => format!(
            "form-data; name=\"{}\"; filename=\"{}\"",
            name(&part.name),
            name(file_name(path))
        ),
    }
}

/// The body of a form with a fixed boundary. `file` writes the content of each file.
fn multipart(
    parts: &[CodePart],
    file: impl Fn(&str) -> Result<String>,
) -> Result<(String, String)> {
    let mut boundary = String::from("----HostdeckBoundary");
    let used = |boundary: &str| {
        parts.iter().any(|p| match &p.content {
            CodePartContent::Text(text) => text.contains(boundary),
            CodePartContent::File(_) => false,
        })
    };
    while used(&boundary) {
        boundary.push('7');
    }
    let mut out = String::new();
    for part in parts {
        let _ = write!(
            out,
            "--{boundary}\r\nContent-Disposition: {}\r\n",
            disposition(part)
        );
        if let Some(kind) = &part.content_type {
            let _ = write!(out, "Content-Type: {kind}\r\n");
        }
        let content = match &part.content {
            CodePartContent::Text(text) => text.clone(),
            CodePartContent::File(path) => file(path)?,
        };
        let _ = write!(out, "\r\n{content}\r\n");
    }
    let _ = write!(out, "--{boundary}--\r\n");
    Ok((format!("multipart/form-data; boundary={boundary}"), out))
}

pub fn wget(r: &CodeRequest) -> Result<String> {
    let mut lines = vec![format!(
        "wget --quiet --content-on-error --output-document=- --method={}",
        posix(&r.method)
    )];
    let mut header = |name: &str, value: &str| {
        lines.push(format!("--header={}", posix(&format!("{name}: {value}"))));
    };
    // Of two with the same name, wget only keeps the last.
    for (name, value) in r.joined_headers() {
        header(&name, &value);
    }
    if matches!(r.body, CodeBody::Text(_) | CodeBody::File(_)) && r.header("content-type").is_none()
    {
        // It would say that it is a form.
        header("Content-Type", "application/octet-stream");
    }
    match &r.body {
        CodeBody::None => {}
        CodeBody::Multipart(parts) => {
            let (kind, body) = multipart(parts, |_| {
                Err(unsupported("wget cannot send files in a form"))
            })?;
            header("Content-Type", &kind);
            lines.push(format!("--body-data={}", posix(&body)));
        }
        CodeBody::File(path) => lines.push(format!("--body-file={}", posix(path))),
        CodeBody::Text(_) | CodeBody::UrlEncoded(_) => {
            lines.push(format!(
                "--body-data={}",
                posix(&r.text().unwrap_or_default())
            ));
        }
    }
    lines.push(posix(&r.url));
    Ok(lines.join(" \\\n  "))
}

/// If HTTPie reads the text as it is: a backslash only disappears before one of its separators.
fn httpie_keeps(text: &str) -> bool {
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c == '\\' && chars.next().is_some_and(|c| ":=@;".contains(c)) {
            return false;
        }
    }
    true
}

/// `name=value`: with `=@` it would read a file, and with `==` it would go to the address.
fn httpie_field(given: &str, value: &str) -> Option<String> {
    let plain = |c: char| c.is_alphanumeric() || "_-. []".contains(c);
    let name = !given.is_empty() && !given.starts_with('-') && given.chars().all(plain);
    (name && !value.starts_with(['=', '@']) && httpie_keeps(value))
        .then(|| format!("{given}={value}"))
}

pub fn httpie(r: &CodeRequest) -> Result<String> {
    let mut headers = r.headers.clone();
    let mut mode = "";
    let mut end = String::new();
    let mut lines = Vec::new();
    match &r.body {
        CodeBody::None => {}
        CodeBody::Text(text) => {
            lines.push(format!("--raw {}", posix(text)));
            if r.header("content-type").is_none() {
                // It would say that it is JSON.
                lines.push("Content-Type:".into());
            }
        }
        CodeBody::UrlEncoded(fields) => {
            let items: Option<Vec<_>> = fields.iter().map(|f| httpie_field(&f.0, &f.1)).collect();
            match items {
                Some(items) if !items.is_empty() => {
                    mode = " --form";
                    lines.extend(items.iter().map(|i| posix(i)));
                }
                _ => lines.push(format!("--raw {}", posix(&r.text().unwrap_or_default()))),
            }
        }
        CodeBody::Multipart(parts) => {
            let items: Option<Vec<_>> = parts
                .iter()
                .map(|part| match (&part.content, &part.content_type) {
                    (CodePartContent::Text(text), None) => httpie_field(&part.name, text),
                    (CodePartContent::Text(_), Some(_)) => None,
                    (CodePartContent::File(path), kind) => {
                        httpie_field(&part.name, "")?;
                        let kind = kind.as_ref();
                        let kind = kind.map(|k| format!(";type={k}")).unwrap_or_default();
                        let fits = httpie_keeps(path) && !path.contains(";type=");
                        fits.then(|| format!("{}@{path}{kind}", part.name))
                    }
                })
                .collect();
            match items {
                Some(items) => {
                    mode = " --multipart";
                    lines.extend(items.iter().map(|i| posix(i)));
                }
                None => {
                    let (kind, body) = multipart(parts, |_| {
                        Err(unsupported(
                            "HTTPie cannot send these fields together with files",
                        ))
                    })?;
                    headers.push(("Content-Type".into(), kind));
                    lines.push(format!("--raw {}", posix(&body)));
                }
            }
        }
        CodeBody::File(path) => end = format!(" \\\n  < {}", posix(path)),
    }
    for (name, value) in &headers {
        if !httpie_keeps(value) {
            return Err(unsupported("HTTPie cannot send this value of a header"));
        }
        lines.push(posix(&match value.chars().next() {
            None => format!("{name};"),
            // `:=` and `:@` mean something else.
            Some('=' | '@') => format!("{name}: {value}"),
            Some(_) => format!("{name}:{value}"),
        }));
    }
    lines.insert(
        0,
        format!("http{mode} {} {}", posix(&r.method), posix(&r.url)),
    );
    Ok(lines.join(" \\\n  ") + &end)
}

/// The text of the request. A file appears as `< path`, as in `.http` files.
pub fn http(r: &CodeRequest) -> Result<String> {
    let after = r.url.split_once("://").map_or(r.url.as_str(), |u| u.1);
    let end = after.find(['/', '?', '#']).unwrap_or(after.len());
    let (host, path) = after.split_at(end);
    let path = path.split('#').next().unwrap_or_default();
    let slash = if path.starts_with('/') { "" } else { "/" };
    let mut out = format!("{} {slash}{path} HTTP/1.1\r\n", r.method);
    if r.header("host").is_none() {
        let host = host.rsplit_once('@').map_or(host, |h| h.1);
        let _ = write!(out, "Host: {host}\r\n");
    }
    for (name, value) in &r.headers {
        let _ = write!(out, "{name}: {value}\r\n");
    }
    let (kind, body, whole) = match &r.body {
        CodeBody::None => (None, String::new(), false),
        CodeBody::File(path) => (None, format!("< {path}"), false),
        CodeBody::Multipart(parts) => {
            let (kind, body) = multipart(parts, |path| Ok(format!("< {path}")))?;
            let files = parts
                .iter()
                .any(|p| matches!(p.content, CodePartContent::File(_)));
            (Some(kind), body, !files)
        }
        _ => (None, r.text().unwrap_or_default(), true),
    };
    if let Some(kind) = kind {
        let _ = write!(out, "Content-Type: {kind}\r\n");
    }
    if whole {
        let _ = write!(out, "Content-Length: {}\r\n", body.len());
    }
    out += "\r\n";
    Ok(out + &body)
}

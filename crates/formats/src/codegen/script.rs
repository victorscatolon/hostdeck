//! JavaScript, Python, PHP and Ruby.
use super::*;
use quote::{javascript as js, php, python as py, ruby as rb};

fn pairs(list: &[(String, String)], q: fn(&str) -> String, middle: &str) -> Vec<String> {
    let line = |(name, value): &(String, String)| format!("{}{middle}{},", q(name), q(value));
    list.iter().map(line).collect()
}

fn has_files(r: &CodeRequest) -> bool {
    match &r.body {
        CodeBody::Multipart(parts) => parts
            .iter()
            .any(|p| matches!(p.content, CodePartContent::File(_))),
        _ => false,
    }
}

/// `form`, for `fetch`, axios and Node.
fn js_form(parts: &[CodePart]) -> String {
    let mut out = String::from("const form = new FormData();\n");
    for part in parts {
        let kind = part.content_type.as_deref();
        let line = match (&part.content, kind) {
            (CodePartContent::Text(text), None) => {
                format!("form.append({}, {});", js(&part.name), js(text))
            }
            (CodePartContent::Text(text), Some(kind)) => format!(
                "form.append({}, new Blob([{}], {{ type: {} }}));",
                js(&part.name),
                js(text),
                js(kind)
            ),
            (CodePartContent::File(path), kind) => {
                let kind = kind
                    .map(|k| format!(", {{ type: {} }}", js(k)))
                    .unwrap_or_default();
                let (path, file) = (js(path), js(file_name(path)));
                format!(
                    "form.append({}, await openAsBlob({path}{kind}), {file});",
                    js(&part.name)
                )
            }
        };
        out += &line;
        out.push('\n');
    }
    out + "\n"
}

/// What comes before the call and the expression with the body.
fn js_body(r: &CodeRequest) -> (String, String, Option<String>) {
    let mut imports = String::new();
    let mut before = String::new();
    let body = match &r.body {
        CodeBody::None => None,
        CodeBody::Text(text) => Some(js(text)),
        CodeBody::UrlEncoded(fields) => {
            let list = fields
                .iter()
                .map(|f| format!("[{}, {}],", js(&f.0), js(&f.1)));
            before = format!(
                "const body = new URLSearchParams([\n{}]);\n\n",
                indented(list, 2)
            );
            Some("body".into())
        }
        CodeBody::Multipart(parts) => {
            if has_files(r) {
                imports = "import { openAsBlob } from \"node:fs\";\n\n".into();
            }
            before = js_form(parts);
            Some("form".into())
        }
        CodeBody::File(path) => {
            imports = "import { readFile } from \"node:fs/promises\";\n\n".into();
            Some(format!("await readFile({})", js(path)))
        }
    };
    (imports, before, body)
}

pub fn fetch(r: &CodeRequest) -> Result<String> {
    let (imports, before, mut body) = js_body(r);
    if let CodeBody::Text(text) = &r.body
        && r.header("content-type").is_none()
    {
        // As a text it would have a type.
        body = Some(format!("new Blob([{}])", js(text)));
    }
    if body.is_some() && matches!(r.method.as_str(), "GET" | "HEAD") {
        return Err(unsupported("fetch cannot send a body with GET or HEAD"));
    }
    let mut out = format!(
        "{imports}{before}const response = await fetch({}, {{\n",
        js(&r.url)
    );
    let _ = writeln!(out, "  method: {},", js(&r.method));
    if !r.headers.is_empty() {
        let list = pairs(&r.joined_headers(), js, ": ");
        let _ = write!(out, "  headers: {{\n{}  }},\n", indented(list, 4));
    }
    if let Some(body) = body {
        let _ = writeln!(out, "  body: {body},");
    }
    out += "});\n\nconsole.log(response.status, await response.text());\n";
    Ok(out)
}

pub fn axios(r: &CodeRequest) -> Result<String> {
    let (imports, before, body) = js_body(r);
    let first = "import axios from \"axios\";\n";
    let imports = if imports.is_empty() {
        format!("{first}\n")
    } else {
        format!("{first}{imports}")
    };
    let mut out = format!("{imports}{before}const response = await axios({{\n");
    let _ = writeln!(out, "  method: {},\n  url: {},", js(&r.method), js(&r.url));
    let mut list = pairs(&r.joined_headers(), js, ": ");
    if matches!(r.body, CodeBody::Text(_) | CodeBody::File(_)) && r.header("content-type").is_none()
    {
        // It would say that it is a form.
        list.push("\"Content-Type\": false,".into());
    }
    if !list.is_empty() {
        let _ = write!(out, "  headers: {{\n{}  }},\n", indented(list, 4));
    }
    if let Some(body) = body {
        let _ = writeln!(out, "  data: {body},");
        if matches!(r.body, CodeBody::Text(_)) {
            // Otherwise it would write a text again as JSON.
            out += "  transformRequest: [(data) => data],
";
        }
    }
    out += "  responseType: \"text\",\n  validateStatus: () => true,\n});\n\n";
    out += "console.log(response.status, response.data);\n";
    Ok(out)
}

pub fn node(r: &CodeRequest) -> Result<String> {
    let module = if r.url.starts_with("http://") {
        "http"
    } else {
        "https"
    };
    let mut imports = format!("import {module} from \"node:{module}\";\n");
    let mut before = String::new();
    let mut headers = pairs_grouped(r);
    let body = match &r.body {
        CodeBody::None => None,
        CodeBody::Text(_) | CodeBody::UrlEncoded(_) => r.text().map(|t| js(&t)),
        CodeBody::File(path) => {
            imports += "import { readFileSync } from \"node:fs\";\n";
            before = format!("const body = readFileSync({});\n\n", js(path));
            Some("body".into())
        }
        CodeBody::Multipart(parts) => {
            if has_files(r) {
                imports += "import { openAsBlob } from \"node:fs\";\n";
            }
            before = js_form(parts);
            before += "const encoded = new Response(form);\nconst body = Buffer.from(await encoded.arrayBuffer());\n\n";
            headers.push("\"Content-Type\": encoded.headers.get(\"content-type\"),".into());
            Some("body".into())
        }
    };
    if let Some(body) = &body {
        headers.push(format!("\"Content-Length\": Buffer.byteLength({body}),"));
    }
    let mut out = format!(
        "{imports}\n{before}const request = {module}.request({}, {{\n",
        js(&r.url)
    );
    let _ = writeln!(out, "  method: {},", js(&r.method));
    if !headers.is_empty() {
        let _ = write!(out, "  headers: {{\n{}  }},\n", indented(headers, 4));
    }
    out += "}, (response) => {\n  const chunks = [];\n  response.on(\"data\", (chunk) => chunks.push(chunk));\n";
    out += "  response.on(\"end\", () => console.log(response.statusCode, Buffer.concat(chunks).toString()));\n});\n\n";
    out += "request.on(\"error\", console.error);\n";
    let _ = writeln!(out, "request.end({});", body.unwrap_or_default());
    Ok(out)
}

/// Repeated names as a list, which Node sends apart.
fn pairs_grouped(r: &CodeRequest) -> Vec<String> {
    r.joined_headers()
        .iter()
        .map(|(name, joined)| {
            let all: Vec<String> = r
                .headers
                .iter()
                .filter(|h| is(&h.0, name))
                .map(|h| js(&h.1))
                .collect();
            match all.len() {
                1 => format!("{}: {},", js(name), js(joined)),
                _ => format!("{}: [{}],", js(name), all.join(", ")),
            }
        })
        .collect()
}

pub fn requests(r: &CodeRequest) -> Result<String> {
    python(r, "requests")
}

pub fn httpx(r: &CodeRequest) -> Result<String> {
    python(r, "httpx")
}

fn python(r: &CodeRequest, library: &str) -> Result<String> {
    let mut before = String::new();
    let mut args = Vec::new();
    let httpx = library == "httpx";
    if !r.headers.is_empty() {
        let list = r.joined_headers();
        // `requests` sends the headers in Latin-1, unless they are bytes.
        let value = |v: &str| match v.is_ascii() {
            true => py(v),
            false => format!("{}.encode()", py(v)),
        };
        let lines = list
            .iter()
            .map(|(n, v)| format!("{}: {},", py(n), value(v)));
        let _ = write!(before, "headers = {{\n{}}}\n", indented(lines, 4));
        args.push("headers=headers".to_owned());
    }
    match &r.body {
        CodeBody::None => {}
        CodeBody::Text(text) => {
            let _ = writeln!(before, "body = {}", py(text));
            args.push(format!(
                "{}=body.encode()",
                if httpx { "content" } else { "data" }
            ));
        }
        CodeBody::UrlEncoded(fields) if !httpx => {
            let lines = fields
                .iter()
                .map(|f| format!("({}, {}),", py(&f.0), py(&f.1)));
            let _ = write!(before, "data = [\n{}]\n", indented(lines, 4));
            args.push("data=data".into());
        }
        // There, repeated names need another form.
        CodeBody::UrlEncoded(_) => {
            let _ = writeln!(before, "body = {}", py(&r.text().unwrap_or_default()));
            args.push("content=body".into());
        }
        CodeBody::Multipart(parts) => {
            let lines = parts.iter().map(|part| {
                let kind = part.content_type.as_deref();
                let kind = kind.map(|k| format!(", {}", py(k))).unwrap_or_default();
                let content = match &part.content {
                    CodePartContent::Text(text) => {
                        format!("None, {}.encode()", py(text))
                    }
                    CodePartContent::File(path) => {
                        format!("{}, open({}, \"rb\")", py(file_name(path)), py(path))
                    }
                };
                format!("({}, ({content}{kind})),", py(&part.name))
            });
            let _ = write!(before, "files = [\n{}]\n", indented(lines, 4));
            args.push("files=files".into());
        }
        CodeBody::File(path) => {
            let _ = writeln!(before, "body = open({}, \"rb\").read()", py(path));
            args.push(format!("{}=body", if httpx { "content" } else { "data" }));
        }
    }
    let mut out = format!("import {library}\n\n{before}");
    if !before.is_empty() {
        out.push('\n');
    }
    let mut lines = vec![format!("{},", py(&r.method)), format!("{},", py(&r.url))];
    lines.extend(args.into_iter().map(|a| a + ","));
    let _ = write!(
        out,
        "response = {library}.request(\n{})\n",
        indented(lines, 4)
    );
    out += "print(response.status_code, response.text)\n";
    Ok(out)
}

pub fn php_curl(r: &CodeRequest) -> Result<String> {
    let mut out = format!("<?php\n\n$curl = curl_init({});\n", php(&r.url));
    let mut options = vec![
        "CURLOPT_RETURNTRANSFER => true,".to_owned(),
        format!("CURLOPT_CUSTOMREQUEST => {},", php(&r.method)),
    ];
    if r.method == "HEAD" {
        options.push("CURLOPT_NOBODY => true,".into());
    }
    let mut headers: Vec<String> = r
        .headers
        .iter()
        .map(|(name, value)| match value.is_empty() {
            true => format!("{},", php(&format!("{name};"))),
            false => format!("{},", php(&format!("{name}: {value}"))),
        })
        .collect();
    if matches!(r.body, CodeBody::Text(_) | CodeBody::File(_)) && r.header("content-type").is_none()
    {
        headers.push("\"Content-Type:\",".into());
    }
    match &r.body {
        CodeBody::None => {}
        CodeBody::Text(_) | CodeBody::UrlEncoded(_) => {
            options.push(format!(
                "CURLOPT_POSTFIELDS => {},",
                php(&r.text().unwrap_or_default())
            ));
        }
        CodeBody::File(path) => {
            options.push(format!(
                "CURLOPT_POSTFIELDS => file_get_contents({}),",
                php(path)
            ));
        }
        CodeBody::Multipart(parts) => {
            let mut names = std::collections::HashSet::new();
            if parts.iter().any(|p| !names.insert(&p.name)) {
                return Err(unsupported("PHP cURL cannot repeat the name of a field"));
            }
            let lines = parts.iter().map(|part| {
                let kind = part.content_type.as_deref();
                let content = match (&part.content, kind) {
                    (CodePartContent::Text(text), None) => php(text),
                    // The only way to give a type to a text, which then has a file name.
                    (CodePartContent::Text(text), Some(kind)) => {
                        format!("new CURLStringFile({}, \"\", {})", php(text), php(kind))
                    }
                    (CodePartContent::File(path), kind) => format!(
                        "new CURLFile({}, {}, {})",
                        php(path),
                        kind.map_or("null".into(), php),
                        php(file_name(path))
                    ),
                };
                format!("{} => {content},", php(&part.name))
            });
            options.push(format!(
                "CURLOPT_POSTFIELDS => [\n{}    ],",
                indented(lines, 8)
            ));
        }
    }
    if !headers.is_empty() {
        options.push(format!(
            "CURLOPT_HTTPHEADER => [\n{}    ],",
            indented(headers, 8)
        ));
    }
    let _ = write!(
        out,
        "curl_setopt_array($curl, [\n{}]);\n\n",
        indented(options, 4)
    );
    out += "$body = curl_exec($curl);\nif ($body === false) {\n    throw new RuntimeException(curl_error($curl));\n}\n";
    out += "echo curl_getinfo($curl, CURLINFO_RESPONSE_CODE), \" \", $body, PHP_EOL;\n";
    Ok(out)
}

pub fn guzzle(r: &CodeRequest) -> Result<String> {
    let mut options = Vec::new();
    if !r.headers.is_empty() {
        let lines = r.joined_headers().into_iter().map(|(name, joined)| {
            let all: Vec<String> = r
                .headers
                .iter()
                .filter(|h| is(&h.0, &name))
                .map(|h| php(&h.1))
                .collect();
            match all.len() {
                1 => format!("{} => {},", php(&name), php(&joined)),
                _ => format!("{} => [{}],", php(&name), all.join(", ")),
            }
        });
        options.push(format!("\"headers\" => [\n{}    ],", indented(lines, 8)));
    }
    match &r.body {
        CodeBody::None => {}
        CodeBody::Text(_) | CodeBody::UrlEncoded(_) => {
            options.push(format!(
                "\"body\" => {},",
                php(&r.text().unwrap_or_default())
            ));
        }
        CodeBody::File(path) => options.push(format!("\"body\" => fopen({}, \"r\"),", php(path))),
        CodeBody::Multipart(parts) => {
            let lines = parts.iter().map(|part| {
                let content = match &part.content {
                    CodePartContent::Text(text) => php(text),
                    CodePartContent::File(path) => format!("fopen({}, \"r\")", php(path)),
                };
                let kind = part.content_type.as_deref();
                let kind = kind
                    .map(|k| format!(", \"headers\" => [\"Content-Type\" => {}]", php(k)))
                    .unwrap_or_default();
                format!(
                    "[\"name\" => {}, \"contents\" => {content}{kind}],",
                    php(&part.name)
                )
            });
            options.push(format!("\"multipart\" => [\n{}    ],", indented(lines, 8)));
        }
    }
    options.push("\"http_errors\" => false,".into());
    Ok(format!(
        "<?php\n\nrequire \"vendor/autoload.php\";\n\n$client = new GuzzleHttp\\Client();\n\
         $response = $client->request({}, {}, [\n{}]);\n\n\
         echo $response->getStatusCode(), \" \", $response->getBody(), PHP_EOL;\n",
        php(&r.method),
        php(&r.url),
        indented(options, 4)
    ))
}

pub fn ruby(r: &CodeRequest) -> Result<String> {
    let mut out = format!("require \"net/http\"\n\nuri = URI({})\n", rb(&r.url));
    let has_body = !matches!(r.body, CodeBody::None);
    let _ = writeln!(
        out,
        "request = Net::HTTPGenericRequest.new({}, {has_body}, {}, uri)",
        rb(&r.method),
        r.method != "HEAD"
    );
    if matches!(r.body, CodeBody::Text(_) | CodeBody::File(_)) && r.header("content-type").is_none()
    {
        // It would say that it is a form.
        out += "request[\"Content-Type\"] = \"application/octet-stream\"\n";
    }
    for (i, (name, value)) in r.headers.iter().enumerate() {
        let again = r.headers[..i].iter().any(|h| is(&h.0, name));
        let _ = match again {
            true => writeln!(out, "request.add_field({}, {})", rb(name), rb(value)),
            false => writeln!(out, "request[{}] = {}", rb(name), rb(value)),
        };
    }
    match &r.body {
        CodeBody::None => {}
        CodeBody::Text(_) | CodeBody::UrlEncoded(_) => {
            let _ = writeln!(out, "request.body = {}", rb(&r.text().unwrap_or_default()));
        }
        CodeBody::File(path) => {
            let _ = writeln!(out, "request.body = File.binread({})", rb(path));
        }
        CodeBody::Multipart(parts) => {
            let lines = parts.iter().map(|part| {
                let kind = part.content_type.as_deref();
                let kind = kind.map(|k| format!("content_type: {}", rb(k)));
                let (content, options) = match &part.content {
                    // Without a file name, the type would be left out.
                    CodePartContent::Text(text) => {
                        (rb(text), kind.map(|k| format!("{k}, filename: \"\"")))
                    }
                    CodePartContent::File(path) => {
                        (format!("File.open({}, \"rb\")", rb(path)), kind)
                    }
                };
                let options = options.map(|o| format!(", {{ {o} }}")).unwrap_or_default();
                format!("[{}, {content}{options}],", rb(&part.name))
            });
            let _ = write!(
                out,
                "request.set_form([\n{}], \"multipart/form-data\")\n",
                indented(lines, 2)
            );
        }
    }
    out += "\nresponse = Net::HTTP.start(uri.hostname, uri.port, use_ssl: uri.scheme == \"https\") do |http|\n";
    out += "  http.request(request)\nend\nputs response.code, response.body\n";
    Ok(out)
}

//! Go, Rust, C#, Java, Kotlin, Swift and Dart.
use super::shell::disposition;
use super::*;
use quote::{csharp as cs, dart as dt, go as g, java as jv, kotlin as kt, rust as rs, swift as sw};

pub fn go(r: &CodeRequest) -> Result<String> {
    let mut imports = vec!["fmt", "io", "net/http"];
    let mut before = String::new();
    const CHECK: &str = "\tif err != nil {\n\t\tpanic(err)\n\t}\n";
    let body = match &r.body {
        CodeBody::None => "nil",
        CodeBody::Text(_) | CodeBody::UrlEncoded(_) => {
            imports.push("strings");
            let text = r.text().unwrap_or_default();
            let _ = writeln!(before, "\tbody := strings.NewReader({})", g(&text));
            "body"
        }
        CodeBody::File(path) => {
            imports.extend(["bytes", "os"]);
            let _ = write!(before, "\tbody, err := os.ReadFile({})\n{CHECK}", g(path));
            "bytes.NewReader(body)"
        }
        CodeBody::Multipart(parts) => {
            imports.extend(["bytes", "mime/multipart", "net/textproto"]);
            before += "\tbody := &bytes.Buffer{}\n\tform := multipart.NewWriter(body)\n";
            for part in parts {
                let head = disposition(part);
                before += "\t{\n\t\theader := textproto.MIMEHeader{}\n";
                let _ = writeln!(
                    before,
                    "\t\theader.Set(\"Content-Disposition\", {})",
                    g(&head)
                );
                if let Some(kind) = &part.content_type {
                    let _ = writeln!(before, "\t\theader.Set(\"Content-Type\", {})", g(kind));
                }
                before += "\t\tpart, err := form.CreatePart(header)\n\t\tif err != nil {\n\t\t\tpanic(err)\n\t\t}\n";
                match &part.content {
                    CodePartContent::Text(text) => {
                        let _ = writeln!(before, "\t\tio.WriteString(part, {})", g(text));
                    }
                    CodePartContent::File(path) => {
                        if !imports.contains(&"os") {
                            imports.push("os");
                        }
                        let _ = writeln!(before, "\t\tdata, err := os.ReadFile({})", g(path));
                        before +=
                            "\t\tif err != nil {\n\t\t\tpanic(err)\n\t\t}\n\t\tpart.Write(data)\n";
                    }
                }
                before += "\t}\n";
            }
            before += "\tform.Close()\n";
            "body"
        }
    };
    imports.sort_unstable();
    let imports: String = imports.iter().map(|i| format!("\t\"{i}\"\n")).collect();
    let mut out = format!("package main\n\nimport (\n{imports})\n\nfunc main() {{\n{before}");
    let _ = write!(
        out,
        "\trequest, err := http.NewRequest({}, {}, {body})\n{CHECK}",
        g(&r.method),
        g(&r.url)
    );
    for (name, value) in &r.headers {
        let _ = match is(name, "host") {
            // As a header it is ignored.
            true => writeln!(out, "\trequest.Host = {}", g(value)),
            false => writeln!(out, "\trequest.Header.Add({}, {})", g(name), g(value)),
        };
    }
    if matches!(r.body, CodeBody::Multipart(_)) {
        out += "\trequest.Header.Set(\"Content-Type\", form.FormDataContentType())\n";
    }
    let _ = write!(
        out,
        "\n\tresponse, err := http.DefaultClient.Do(request)\n{CHECK}\tdefer response.Body.Close()\n\
         \tdata, err := io.ReadAll(response.Body)\n{CHECK}\tfmt.Println(response.StatusCode, string(data))\n}}\n"
    );
    Ok(out)
}

pub fn rust(r: &CodeRequest) -> Result<String> {
    let multipart = matches!(r.body, CodeBody::Multipart(_));
    let mut out = format!(
        "// reqwest = {{ version = \"0.13\", features = [\"blocking\"{}] }}\n",
        if multipart { ", \"multipart\"" } else { "" }
    );
    out += "fn main() -> Result<(), Box<dyn std::error::Error>> {\n";
    if let CodeBody::Multipart(parts) = &r.body {
        out += "    use reqwest::blocking::multipart::{Form, Part};\n    let form = Form::new()\n";
        for part in parts {
            let mut value = match &part.content {
                CodePartContent::Text(text) => format!("Part::text({})", rs(text)),
                CodePartContent::File(path) => format!("Part::file({})?", rs(path)),
            };
            if let Some(kind) = &part.content_type {
                let _ = write!(value, ".mime_str({})?", rs(kind));
            }
            let _ = writeln!(out, "        .part({}, {value})", rs(&part.name));
        }
        out.truncate(out.trim_end().len());
        out += ";\n";
    }
    let _ = write!(
        out,
        "    let response = reqwest::blocking::Client::new()\n        .request({}.parse()?, {})\n",
        rs(&r.method),
        rs(&r.url)
    );
    for (name, value) in &r.headers {
        let _ = writeln!(out, "        .header({}, {})", rs(name), rs(value));
    }
    match &r.body {
        CodeBody::None => {}
        CodeBody::Text(_) | CodeBody::UrlEncoded(_) => {
            let _ = writeln!(out, "        .body({})", rs(&r.text().unwrap_or_default()));
        }
        CodeBody::File(path) => {
            let _ = writeln!(out, "        .body(std::fs::File::open({})?)", rs(path));
        }
        CodeBody::Multipart(_) => out += "        .multipart(form)\n",
    }
    out += "        .send()?;\n    println!(\"{} {}\", response.status(), response.text()?);\n    Ok(())\n}\n";
    Ok(out)
}

pub fn csharp(r: &CodeRequest) -> Result<String> {
    let mut out = String::from(
        "using System;\nusing System.IO;\nusing System.Net.Http;\nusing System.Text;\n\n",
    );
    out += "using var client = new HttpClient();\n";
    let _ = writeln!(
        out,
        "using var request = new HttpRequestMessage(new HttpMethod({}), {});",
        cs(&r.method),
        cs(&r.url)
    );
    match &r.body {
        CodeBody::None => {}
        CodeBody::Text(_) | CodeBody::UrlEncoded(_) => {
            // `StringContent` would add its own type.
            let text = r.text().unwrap_or_default();
            let _ = writeln!(
                out,
                "request.Content = new ByteArrayContent(Encoding.UTF8.GetBytes({}));",
                cs(&text)
            );
        }
        CodeBody::File(path) => {
            let _ = writeln!(
                out,
                "request.Content = new StreamContent(File.OpenRead({}));",
                cs(path)
            );
        }
        CodeBody::Multipart(parts) => {
            out += "var form = new MultipartFormDataContent();\n";
            for (i, part) in parts.iter().enumerate() {
                let content = match &part.content {
                    CodePartContent::Text(text) => {
                        format!("new ByteArrayContent(Encoding.UTF8.GetBytes({}))", cs(text))
                    }
                    CodePartContent::File(path) => {
                        format!("new StreamContent(File.OpenRead({}))", cs(path))
                    }
                };
                let _ = writeln!(out, "var part{i} = {content};");
                if let Some(kind) = &part.content_type {
                    let _ = writeln!(
                        out,
                        "part{i}.Headers.TryAddWithoutValidation(\"Content-Type\", {});",
                        cs(kind)
                    );
                }
                let mut head = cs(&disposition(part));
                if !head.is_ascii() {
                    // Headers are written in Latin-1: each byte of the UTF-8 becomes a character.
                    head = format!("Encoding.Latin1.GetString(Encoding.UTF8.GetBytes({head}))");
                }
                let _ = writeln!(
                    out,
                    "part{i}.Headers.TryAddWithoutValidation(\"Content-Disposition\", {head});\nform.Add(part{i});"
                );
            }
            out += "request.Content = form;\n";
        }
    }
    for (name, value) in &r.headers {
        let place = match is(name, "content-type") && !matches!(r.body, CodeBody::None) {
            true => "request.Content.Headers",
            false => "request.Headers",
        };
        let _ = writeln!(
            out,
            "{place}.TryAddWithoutValidation({}, {});",
            cs(name),
            cs(value)
        );
    }
    out += "\nusing var response = await client.SendAsync(request);\n";
    out += "Console.WriteLine($\"{(int)response.StatusCode} {await response.Content.ReadAsStringAsync()}\");\n";
    Ok(out)
}

pub fn java(r: &CodeRequest) -> Result<String> {
    let mut before = String::new();
    let mut kind = String::new();
    let publisher = match &r.body {
        CodeBody::None => "HttpRequest.BodyPublishers.noBody()".to_owned(),
        CodeBody::Text(_) | CodeBody::UrlEncoded(_) => {
            let text = r.text().unwrap_or_default();
            // A constant holds up to 65535 bytes.
            if text.len() > 60_000 {
                return Err(unsupported("the body is too large for a text in Java"));
            }
            format!("HttpRequest.BodyPublishers.ofString({})", jv(&text))
        }
        CodeBody::File(path) => {
            format!("HttpRequest.BodyPublishers.ofFile(Path.of({}))", jv(path))
        }
        CodeBody::Multipart(parts) => {
            before += "        var boundary = \"----\" + UUID.randomUUID();\n        var body = new ByteArrayOutputStream();\n";
            for part in parts {
                let mut head = format!("Content-Disposition: {}", disposition(part));
                if let Some(kind) = &part.content_type {
                    let _ = write!(head, "\r\nContent-Type: {kind}");
                }
                let _ = writeln!(
                    before,
                    "        body.write((\"--\" + boundary + \"\\r\\n\" + {} + \"\\r\\n\\r\\n\").getBytes(StandardCharsets.UTF_8));",
                    jv(&head)
                );
                let content = match &part.content {
                    CodePartContent::Text(text) => {
                        format!("{}.getBytes(StandardCharsets.UTF_8)", jv(text))
                    }
                    CodePartContent::File(path) => {
                        format!("Files.readAllBytes(Path.of({}))", jv(path))
                    }
                };
                let _ = writeln!(before, "        body.write({content});");
                before += "        body.write(\"\\r\\n\".getBytes(StandardCharsets.UTF_8));\n";
            }
            before += "        body.write((\"--\" + boundary + \"--\\r\\n\").getBytes(StandardCharsets.UTF_8));\n";
            kind = "            .header(\"Content-Type\", \"multipart/form-data; boundary=\" + boundary)\n".into();
            "HttpRequest.BodyPublishers.ofByteArray(body.toByteArray())".into()
        }
    };
    let mut out = String::from(
        "import java.io.ByteArrayOutputStream;\nimport java.net.URI;\nimport java.net.http.HttpClient;\n\
         import java.net.http.HttpRequest;\nimport java.net.http.HttpResponse;\nimport java.nio.charset.StandardCharsets;\n\
         import java.nio.file.Files;\nimport java.nio.file.Path;\nimport java.util.UUID;\n\n\
         public class Main {\n    public static void main(String[] args) throws Exception {\n",
    );
    out += &before;
    let _ = write!(
        out,
        "        var request = HttpRequest.newBuilder(URI.create({}))\n            .method({}, {publisher})\n",
        jv(&r.url),
        jv(&r.method)
    );
    for (name, value) in &r.headers {
        // The client refuses these.
        if ["host", "upgrade", "expect"].iter().any(|h| is(name, h)) {
            let _ = writeln!(
                out,
                "            // {name} is up to the client, which refuses it."
            );
            continue;
        }
        let _ = writeln!(out, "            .header({}, {})", jv(name), jv(value));
    }
    out += &kind;
    out += "            .build();\n        var response = HttpClient.newHttpClient().send(request, HttpResponse.BodyHandlers.ofString());\n";
    out +=
        "        System.out.println(response.statusCode() + \" \" + response.body());\n    }\n}\n";
    Ok(out)
}

pub fn kotlin(r: &CodeRequest) -> Result<String> {
    // It adds a type to a text with one, and not to bytes without it.
    let media = |kind: Option<&str>| match kind {
        Some(kind) => format!("{}.toMediaTypeOrNull()", kt(kind)),
        None => "null".into(),
    };
    let own = r.header("content-type");
    let needs = matches!(
        r.method.as_str(),
        "POST" | "PUT" | "PATCH" | "PROPPATCH" | "REPORT"
    );
    let mut before = String::new();
    let body = match &r.body {
        CodeBody::None if needs => "ByteArray(0).toRequestBody()".into(),
        CodeBody::None => "null".into(),
        CodeBody::Text(_) | CodeBody::UrlEncoded(_) => {
            let text = r.text().unwrap_or_default();
            format!("{}.toByteArray().toRequestBody({})", kt(&text), media(own))
        }
        CodeBody::File(path) => format!("File({}).asRequestBody({})", kt(path), media(own)),
        CodeBody::Multipart(parts) => {
            before += "    val form = MultipartBody.Builder().setType(MultipartBody.FORM)\n";
            for part in parts {
                let kind = media(part.content_type.as_deref());
                let _ = match &part.content {
                    CodePartContent::Text(text) => writeln!(
                        before,
                        "        .addFormDataPart({}, null, {}.toByteArray().toRequestBody({kind}))",
                        kt(&part.name),
                        kt(text)
                    ),
                    CodePartContent::File(path) => writeln!(
                        before,
                        "        .addFormDataPart({}, {}, File({}).asRequestBody({kind}))",
                        kt(&part.name),
                        kt(file_name(path)),
                        kt(path)
                    ),
                };
            }
            before += "        .build()\n";
            "form".into()
        }
    };
    if body != "null" && matches!(r.method.as_str(), "GET" | "HEAD") {
        return Err(unsupported("OkHttp cannot send a body with GET or HEAD"));
    }
    let mut out = String::from(
        "import java.io.File\nimport okhttp3.MediaType.Companion.toMediaTypeOrNull\nimport okhttp3.MultipartBody\n\
         import okhttp3.OkHttpClient\nimport okhttp3.Request\nimport okhttp3.RequestBody.Companion.asRequestBody\n\
         import okhttp3.RequestBody.Companion.toRequestBody\n\nfun main() {\n",
    );
    out += &before;
    let _ = write!(
        out,
        "    val request = Request.Builder()\n        .url({})\n        .method({}, {body})\n",
        kt(&r.url),
        kt(&r.method)
    );
    for (name, value) in &r.headers {
        let _ = writeln!(out, "        .addHeader({}, {})", kt(name), kt(value));
    }
    out += "        .build()\n    OkHttpClient().newCall(request).execute().use { response ->\n";
    out += "        println(\"${response.code} ${response.body?.string()}\")\n    }\n}\n";
    Ok(out)
}

pub fn swift(r: &CodeRequest) -> Result<String> {
    let mut out = String::from(
        "import Foundation\n#if canImport(FoundationNetworking)\nimport FoundationNetworking\n#endif\n\n",
    );
    let _ = writeln!(
        out,
        "var request = URLRequest(url: URL(string: {})!)",
        sw(&r.url)
    );
    let _ = writeln!(out, "request.httpMethod = {}", sw(&r.method));
    let mut headers = r.joined_headers();
    if matches!(r.body, CodeBody::Text(_) | CodeBody::File(_)) && r.header("content-type").is_none()
    {
        // On Linux it would say that it is a form.
        headers.push(("Content-Type".into(), "application/octet-stream".into()));
    }
    for (name, value) in &headers {
        let _ = writeln!(
            out,
            "request.setValue({}, forHTTPHeaderField: {})",
            sw(value),
            sw(name)
        );
    }
    match &r.body {
        CodeBody::None => {}
        CodeBody::Text(_) | CodeBody::UrlEncoded(_) => {
            let text = r.text().unwrap_or_default();
            let _ = writeln!(out, "request.httpBody = Data({}.utf8)", sw(&text));
        }
        CodeBody::File(path) => {
            let _ = writeln!(
                out,
                "request.httpBody = try Data(contentsOf: URL(fileURLWithPath: {}))",
                sw(path)
            );
        }
        CodeBody::Multipart(parts) => {
            out += "\nlet boundary = \"----\\(UUID().uuidString)\"\nvar body = Data()\n";
            for part in parts {
                let mut head = format!("Content-Disposition: {}", disposition(part));
                if let Some(kind) = &part.content_type {
                    let _ = write!(head, "\r\nContent-Type: {kind}");
                }
                let _ = writeln!(
                    out,
                    "body.append(Data((\"--\\(boundary)\\r\\n\" + {} + \"\\r\\n\\r\\n\").utf8))",
                    sw(&head)
                );
                let content = match &part.content {
                    CodePartContent::Text(text) => format!("Data({}.utf8)", sw(text)),
                    CodePartContent::File(path) => {
                        format!("try Data(contentsOf: URL(fileURLWithPath: {}))", sw(path))
                    }
                };
                let _ = writeln!(
                    out,
                    "body.append({content})\nbody.append(Data(\"\\r\\n\".utf8))"
                );
            }
            out += "body.append(Data(\"--\\(boundary)--\\r\\n\".utf8))\nrequest.httpBody = body\n";
            out += "request.setValue(\"multipart/form-data; boundary=\\(boundary)\", forHTTPHeaderField: \"Content-Type\")\n";
        }
    }
    out += "\nlet (data, response) = try await URLSession.shared.data(for: request)\n";
    out +=
        "print((response as! HTTPURLResponse).statusCode, String(decoding: data, as: UTF8.self))\n";
    Ok(out)
}

pub fn dart(r: &CodeRequest) -> Result<String> {
    let mut imports = String::new();
    let multipart = matches!(r.body, CodeBody::Multipart(_));
    let class = if multipart {
        "MultipartRequest"
    } else {
        "Request"
    };
    let mut body = String::new();
    match &r.body {
        CodeBody::None => {}
        CodeBody::Text(_) | CodeBody::UrlEncoded(_) => {
            // As a text it would change the type of the content.
            imports += "import 'dart:convert';\n";
            let text = r.text().unwrap_or_default();
            let _ = writeln!(body, "  request.bodyBytes = utf8.encode({});", dt(&text));
        }
        CodeBody::File(path) => {
            imports += "import 'dart:io';\n";
            let _ = writeln!(
                body,
                "  request.bodyBytes = await File({}).readAsBytes();",
                dt(path)
            );
        }
        CodeBody::Multipart(parts) => {
            for part in parts {
                let kind = part.content_type.as_deref();
                if kind.is_some() && !imports.contains("MediaType") {
                    imports += "import 'package:http_parser/http_parser.dart' show MediaType;\n";
                }
                let kind = kind
                    .map(|k| format!(", contentType: MediaType.parse({})", dt(k)))
                    .unwrap_or_default();
                let _ = match &part.content {
                    // `fromString` would add a charset to the type.
                    CodePartContent::Text(text) if !kind.is_empty() => {
                        if !imports.contains("dart:convert") {
                            imports.insert_str(0, "import 'dart:convert';\n");
                        }
                        writeln!(
                            body,
                            "  request.files.add(http.MultipartFile.fromBytes({}, utf8.encode({}){kind}));",
                            dt(&part.name),
                            dt(text)
                        )
                    }
                    CodePartContent::Text(text) => writeln!(
                        body,
                        "  request.files.add(http.MultipartFile.fromString({}, {}{kind}));",
                        dt(&part.name),
                        dt(text)
                    ),
                    CodePartContent::File(path) => writeln!(
                        body,
                        "  request.files.add(await http.MultipartFile.fromPath({}, {}{kind}));",
                        dt(&part.name),
                        dt(path)
                    ),
                };
            }
        }
    }
    let split = imports.find("import 'package").unwrap_or(imports.len());
    let (sdk, packages) = imports.split_at(split);
    let gap = if sdk.is_empty() { "" } else { "\n" };
    let mut out = format!("{sdk}{gap}import 'package:http/http.dart' as http;\n{packages}\n");
    out += "Future<void> main() async {\n";
    let _ = writeln!(
        out,
        "  final request = http.{class}({}, Uri.parse({}));",
        dt(&r.method),
        dt(&r.url)
    );
    for (name, value) in r.joined_headers() {
        let _ = writeln!(out, "  request.headers[{}] = {};", dt(&name), dt(&value));
    }
    out += &body;
    out += "  final response = await http.Response.fromStream(await request.send());\n";
    out += "  print('${response.statusCode} ${response.body}');\n}\n";
    Ok(out)
}

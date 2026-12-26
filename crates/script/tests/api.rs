//! The `pm` API and what is around it, in a real script process.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod common;
use common::*;
use portopus_core::api::*;
use portopus_script::*;
use std::time::Duration;
use tokio_util::sync::CancellationToken;

#[tokio::test]
async fn tests_in_every_form() {
    let out = run(post(
        r#"
pm.test("sync", () => { pm.expect(1).to.equal(1); });
pm.test("fails", () => { pm.expect({ a: 1 }).to.eql({ a: 2 }); });
pm.test("throws", () => { undefinedName(); });
pm.test("returns an assertion", () => pm.expect(true).to.be.true);
pm.test("done", (done) => { setTimeout(() => done(), 5); });
pm.test("done with error", (done) => { setTimeout(() => done(new Error("late")), 5); });
pm.test("async", async () => { await new Promise((r) => setTimeout(r, 5)); pm.expect(1).to.equal(2); });
pm.test("async ok", async () => { await null; });
pm.test("never", (done) => {});
pm.test("no function");
pm.test.skip("skipped", () => { throw 1; });
pm.test("chain", () => {}).test("chained", () => {});
"#,
    ))
    .await;
    assert!(out.error.is_none(), "{:?}", out.error);
    let mut tests = tests(&out);
    tests.sort();
    assert_eq!(
        tests,
        [
            "async ok: ok",
            "async: expected 1 to equal 2",
            "chain: ok",
            "chained: ok",
            "done with error: Error: late",
            "done: ok",
            "fails: expected { a: 1 } to deeply equal { a: 2 }",
            "never: the test did not finish: its callback was not called, or its promise did not settle",
            "no function: ok",
            "returns an assertion: ok",
            "skipped: skipped",
            "sync: ok",
            "throws: ReferenceError: undefinedName is not defined",
        ]
    );
}

#[tokio::test]
async fn assertions_of_postman() {
    passed(&run(post(
        r#"
const r = pm.response;
const schema = { type: "object", required: ["id"], properties: { id: { type: "integer" }, tags: { type: "array" } } };
pm.test("status", () => { r.to.have.status(200); r.to.have.status("OK"); r.to.not.have.status(404); });
pm.test("classes", () => { r.to.be.ok; r.to.be.success; r.to.not.be.error; r.to.not.be.clientError; r.to.not.be.notFound; });
pm.test("body", () => { r.to.be.withBody; r.to.be.json; r.to.have.body(); r.to.have.body(/Porto/); });
pm.test("json body", () => { r.to.have.jsonBody(); r.to.have.jsonBody("address.city", "Porto"); r.to.not.have.jsonBody("nope"); });
pm.test("headers", () => { r.to.have.header("content-type"); r.to.have.header("X-Id", "abc"); r.to.not.have.header("X-No"); });
pm.test("schema", () => { r.to.have.jsonSchema(schema); pm.expect({ id: "x" }).to.not.have.jsonSchema(schema); });
pm.test("time", () => { pm.expect(r.responseTime).to.be.below(200); r.to.have.responseTime.below(100); });
pm.test("request", () => { pm.request.to.have.header("Accept"); });
pm.test("messages", () => {
    pm.expect(() => r.to.have.status(201)).to.throw("expected response to have status code 201 but got 200");
    pm.expect(() => r.to.have.jsonSchema({ required: ["zip"] })).to.throw("data should have required property 'zip'");
    pm.expect(() => pm.expect(1).to.be.potato).to.throw("Invalid Chai property: potato");
});
"#,
    ))
    .await);
}

#[tokio::test]
async fn the_response() {
    passed(&run(post(
        r#"
const r = pm.response;
pm.test("fields", () => {
    pm.expect(r.code).to.equal(200);
    pm.expect(r.status).to.equal("OK");
    pm.expect(r.reason()).to.equal("OK");
    pm.expect(r.responseTime).to.equal(12.5);
    pm.expect(r.responseSize).to.equal(r.text().length);
    pm.expect(r.size().body).to.equal(r.text().length);
    pm.expect(r.headers.get("content-type")).to.include("json");
    pm.expect(r.headers.has("X-Id")).to.be.true;
    pm.expect(r.headers.toObject()).to.have.property("x-id", "abc");
    pm.expect(r.cookies.get("session")).to.equal("s1");
    pm.expect(r.dataURI()).to.match(/^data:application\/json;base64, eyJ/);
    pm.expect(r.contentInfo().mimeFormat).to.equal("json");
    pm.expect(r.encoding()).to.have.property("format");
    pm.expect(Buffer.isBuffer(r.stream)).to.be.true;
    pm.expect(r.stream.toString()).to.equal(r.text());
    pm.expect(r.json((k, v) => (k === "id" ? v + 1 : v)).id).to.equal(2);
});
pm.test("is a response of the SDK", () => pm.expect(require("postman-collection").Response.isResponse(r)).to.be.true);
"#,
    ))
    .await);

    let mut latin = post(
        "pm.test('charset', () => pm.expect(pm.response.text()).to.equal('café')); pm.test('json', () => pm.expect(pm.response).to.be.json)",
    );
    let response = latin.response.as_mut().unwrap();
    response.headers = vec![header("Content-Type", "text/plain; charset=ISO-8859-1")];
    response.body = b"caf\xe9".to_vec();
    let out = run(latin).await;
    assert_eq!(tests(&out)[0], "charset: ok");
    assert!(
        tests(&out)[1].contains("expected response body to be a valid json but got error"),
        "{:?}",
        tests(&out)
    );

    let mut bom = post("pm.test('mark', () => pm.expect(pm.response.json()).to.eql({ a: 1 }))");
    bom.response.as_mut().unwrap().body = b"\xef\xbb\xbf{\"a\":1}".to_vec();
    passed(&run(bom).await);
}

#[tokio::test]
async fn a_request_comes_back_with_only_what_changed() {
    let mut original = pre("pm.request.headers.has('Accept'); pm.request.url.toString();");
    // Not how the SDK would write it.
    original.request.url = "{{host}}/a b?x=1&&y".into();
    original.request.body = ScriptBody::Graphql {
        query: "{ me }".into(),
        variables: "{ }".into(),
    };
    original.request.auth = serde_json::json!({ "type": "bearer", "bearer": [{ "key": "token", "value": "{{token}}" }], "extra": 1 });
    let out = run(original.clone()).await;
    assert!(out.error.is_none(), "{:?}", out.error);
    assert_eq!(out.request, original.request);

    let mut changed = pre(r#"
pm.request.method = "POST";
pm.request.url.query.add({ key: "page", value: "2" });
pm.request.headers.add({ key: "X-New", value: "1" });
pm.request.headers.upsert({ key: "accept", value: "text/plain" });
pm.request.addHeader({ key: "X-Other", value: 7 });
pm.request.headers.add({ key: "X-Off", value: "1", disabled: true });
pm.request.removeHeader("X-Old");
pm.request.body.update({ mode: "raw", raw: JSON.stringify({ a: 1 }), options: { raw: { language: "json" } } });
pm.request.auth.use("basic", { username: "u", password: "p" });
"#);
    changed.request.headers.push(header("X-Old", "1"));
    changed.request.body = ScriptBody::Raw {
        raw: "old".into(),
        language: "text".into(),
    };
    changed.request.auth =
        serde_json::json!({ "type": "bearer", "bearer": [{ "key": "token", "value": "t" }] });
    let out = run(changed).await;
    assert!(out.error.is_none(), "{:?}", out.error);
    let r = out.request;
    assert_eq!(
        (r.id.as_str(), r.name.as_str(), r.method.as_str()),
        ("r1", "Get user", "POST")
    );
    assert_eq!(r.url, "https://api.test/users/1?full=true&page=2");
    let headers: Vec<_> = r
        .headers
        .iter()
        .map(|h| format!("{}={}", h.name, h.value))
        .collect();
    assert_eq!(headers, ["accept=text/plain", "X-New=1", "X-Other=7"]);
    assert_eq!(
        r.body,
        ScriptBody::Raw {
            raw: "{\"a\":1}".into(),
            language: "json".into()
        }
    );
    let auth = serde_json::json!({ "type": "basic", "basic": [{ "key": "username", "value": "u" }, { "key": "password", "value": "p" }] });
    assert_eq!(r.auth, auth);
}

#[tokio::test]
async fn parts_of_the_request_can_be_replaced() {
    let out = run(pre(
        "pm.request.url = 'https://other.test/x?a=1'; pm.request.body = { mode: 'urlencoded', urlencoded: [{ key: 'a', value: '1' }, { key: 'b', value: '2', disabled: true }] };
         pm.test('kept', () => pm.expect(pm.request.method).to.equal('GET'));",
    ))
    .await;
    passed(&out);
    assert_eq!(out.request.url, "https://other.test/x?a=1");
    assert_eq!(
        out.request.body,
        ScriptBody::Urlencoded {
            urlencoded: vec![header("a", "1")]
        }
    );

    // The app keeps the files: what the script does with them has no effect.
    let mut file = pre("pm.request.body.update('text')");
    file.request.body = ScriptBody::File;
    assert_eq!(run(file).await.request.body, ScriptBody::File);
}

#[tokio::test]
async fn variables_and_their_order() {
    let mut script = pre(r#"
pm.test("order", () => {
    pm.expect(pm.variables.get("host")).to.equal("api.test");
    pm.expect(pm.collectionVariables.get("host")).to.equal("collection");
    pm.expect(pm.variables.get("version")).to.equal("2");
    pm.expect(pm.variables.get("who")).to.equal("global");
    pm.expect(pm.variables.get("row")).to.equal(7);
    pm.expect(pm.variables.get("nope")).to.equal(undefined);
    pm.variables.set("host", "local");
    pm.expect(pm.variables.get("host")).to.equal("local");
    pm.expect(pm.environment.get("host")).to.equal("api.test");
    pm.expect(pm.variables.has("row")).to.be.true;
});
pm.test("replace", () => {
    pm.expect(pm.variables.replaceIn("{{host}}/{{version}}/{{nope}}")).to.equal("local/2/{{nope}}");
    pm.expect(pm.variables.replaceIn("{{$guid}}")).to.match(/^[0-9a-f-]{36}$/);
    pm.expect(pm.variables.replaceIn("{{$randomEmail}}")).to.include("@");
    pm.expect(pm.environment.replaceIn("{{host}}")).to.equal("api.test");
    pm.expect(pm.variables.replaceIn({ a: "{{version}}" })).to.eql({ a: "2" });
});
pm.test("data", () => {
    pm.expect(pm.iterationData.get("row")).to.equal(7);
    pm.expect(pm.iterationData.toObject()).to.eql({ row: 7 });
    pm.expect(data.row).to.equal(7);
});
pm.test("name", () => pm.expect(pm.environment.name).to.equal("Staging"));
pm.environment.set("a", "1");
pm.environment.set("a", "2");
pm.environment.unset("host");
pm.environment.unset("never was");
pm.globals.clear();
pm.collectionVariables.set("o", { x: [1] });
pm.collectionVariables.set("n", null);
pm.test("after", () => { pm.expect(pm.environment.has("host")).to.be.false; pm.expect(pm.globals.toObject()).to.eql({}); });
"#);
    script.data.insert("row".into(), 7.into());
    let out = run(script).await;
    passed(&out);
    let changes: Vec<_> = out
        .changes
        .iter()
        .map(|c| {
            (
                c.scope,
                c.key.as_str(),
                c.value.as_ref().map(|v| v.expose()),
            )
        })
        .collect();
    assert_eq!(
        changes,
        [
            (ApiScope::Local, "host", Some("local")),
            (ApiScope::Environment, "a", Some("2")),
            (ApiScope::Environment, "host", None),
            (ApiScope::Global, "who", None),
            (ApiScope::Collection, "o", Some("{\"x\":[1]}")),
            (ApiScope::Collection, "n", Some("")),
        ]
    );
}

#[tokio::test]
async fn values_keep_their_type_between_the_scripts_of_a_session() {
    let (bridge, cancel) = (FakeBridge::default(), CancellationToken::new());
    let mut session = host().session();
    let source = "pm.environment.set('n', 5); pm.environment.set('o', { a: 1 }); pm.environment.set('z', null); pm.environment.set('s', '5'); pm.environment.set('edited', 1)";
    let out = session.run(&pre(source), &bridge, &limits(), &cancel).await;
    let mut next = post(
        "pm.test('types', () => { const e = pm.environment; pm.expect(e.get('n')).to.equal(5); pm.expect(e.get('o')).to.eql({ a: 1 });
          pm.expect(e.get('z')).to.equal(null); pm.expect(e.get('s')).to.equal('5'); pm.expect(e.get('edited')).to.equal('2'); })",
    );
    next.variables = vec![(
        ApiScope::Environment,
        out.changes
            .iter()
            .map(|c| {
                variable(
                    &c.key,
                    c.value
                        .as_ref()
                        .map(|v| if c.key == "edited" { "2" } else { v.expose() }),
                )
            })
            .collect(),
    )];
    passed(&session.run(&next, &bridge, &limits(), &cancel).await);
}

#[tokio::test]
async fn secrets_are_only_asked_for_when_read_and_do_not_show() {
    let bridge = FakeBridge {
        secrets: [(
            (ApiScope::Environment, "token".to_owned()),
            "s3cr3t-value".to_owned(),
        )]
        .into(),
        vault: [("deploy".to_owned(), "from-the-vault".to_owned())].into(),
        ..FakeBridge::default()
    };
    let out = run_with(&pre("pm.test('has', () => pm.expect(pm.environment.has('token')).to.be.true); pm.environment.get('host'); environment.host; pm.variables.replaceIn('{{host}}')"), &bridge).await;
    passed(&out);
    assert!(bridge.asked.lock().unwrap().is_empty());

    let out = run_with(
        &pre(
            r#"
const token = pm.environment.get("token");
pm.test("value", () => { pm.expect(token).to.equal("s3cr3t-value"); pm.expect(pm.variables.get("token")).to.equal(token); });
pm.test("others", () => {
    pm.expect(pm.variables.replaceIn("Bearer {{token}}")).to.equal("Bearer s3cr3t-value");
    pm.expect(pm.environment.toObject()).to.eql({ host: "api.test", token });
    pm.expect(environment.token).to.equal(token);
});
pm.test("vault", async () => {
    pm.expect(await pm.vault.get("deploy")).to.equal("from-the-vault");
    pm.expect(await pm.vault.get("none")).to.equal(undefined);
});
console.log("token is", token);
await pm.sendRequest({ url: "https://api.test/x?t=" + token, header: { Authorization: "Bearer " + token }, method: "POST", body: token });
await pm.vault.get("deploy").then((v) => console.log(v));
pm.test("hidden " + token, () => {});
throw new Error("bad " + token);
"#,
        ),
        &bridge,
    )
    .await;
    let error = out.error.clone().unwrap();
    assert_eq!(error.message, "Error: bad ***");
    assert_eq!(*bridge.asked.lock().unwrap(), ["token"]);
    assert!(bridge.sent.lock().unwrap()[0].url.ends_with("s3cr3t-value"));
    assert!(
        tests(&out).iter().all(|t| t.ends_with(": ok")),
        "{:?}",
        tests(&out)
    );
    let shown = format!("{:?} {:?}", out.logs, out.tests);
    assert!(shown.contains("token is ***"));
    assert!(
        !shown.contains("s3cr3t") && !shown.contains("from-the-vault"),
        "{shown}"
    );
}

#[tokio::test]
async fn sending_requests() {
    let bridge = FakeBridge::default();
    let out = run_with(
        &pre(
            r#"
pm.test("text", async () => {
    const r = await pm.sendRequest("https://api.test/one");
    pm.expect(r.code).to.equal(200);
    pm.expect(r).to.have.status(200);
    pm.expect(r.json().method).to.equal("GET");
});
pm.test("callback", (done) => {
    pm.sendRequest({ url: "https://api.test/two", method: "post", header: ["A: 1", "B: 2"], body: { mode: "raw", raw: { a: 1 } } }, function (err, res, history) {
        pm.expect(err).to.equal(null);
        pm.expect(res.json().body.raw).to.equal('{"a":1}');
        pm.expect(history.cookies.get("session")).to.equal("s1");
        done();
    });
});
pm.test("form", async () => {
    const r = await pm.sendRequest({ url: "https://api.test/three", method: "POST", header: { C: "3" }, body: { mode: "urlencoded", urlencoded: [{ key: "x", value: "1" }] } });
    pm.expect(r.json().body.urlencoded).to.eql([{ name: "x", value: "1" }]);
});
pm.test("error by callback", (done) => {
    pm.sendRequest("https://api.test/fail", (err, res) => { pm.expect(err.message).to.equal("connection refused"); pm.expect(res).to.equal(undefined); done(); });
});
pm.test("error by promise", async () => {
    let e; try { await pm.sendRequest("https://api.test/fail"); } catch (x) { e = x; }
    pm.expect(e).to.be.an("error").with.property("message", "connection refused");
});
pm.test("files", async () => {
    let e; try { await pm.sendRequest({ url: "https://a.test", method: "POST", body: { mode: "file", file: { src: "/etc/passwd" } } }); } catch (x) { e = x; }
    pm.expect(e.message).to.include("cannot send files");
});
"#,
        ),
        &bridge,
    )
    .await;
    passed(&out);
    assert_eq!(out.tests.len(), 6);
    let sent = bridge.sent.lock().unwrap();
    assert_eq!(sent.len(), 5);
    let two = sent.iter().find(|r| r.url.ends_with("two")).unwrap();
    assert_eq!(two.method, "POST");
    assert_eq!(two.headers, [header("A", "1"), header("B", "2")]);
    let requests: Vec<_> = out.logs.iter().filter(|l| l.request.is_some()).collect();
    assert_eq!(requests.len(), 5);
    assert!(requests.iter().any(|l| l.level == ApiLogLevel::Error
        && l.text == "connection refused"
        && l.status.is_none()));
    assert_eq!(requests.iter().filter(|l| l.status == Some(200)).count(), 3);
}

#[tokio::test]
async fn execution_and_info() {
    let out = run(post(
        r#"
pm.test("info", () => {
    pm.expect(pm.info.eventName).to.equal("test");
    pm.expect(pm.info.iteration).to.equal(1);
    pm.expect(pm.info.iterationCount).to.equal(3);
    pm.expect(pm.info.requestName).to.equal("Get user");
    pm.expect(pm.info.requestId).to.equal("r1");
    pm.expect(iteration).to.equal(1);
});
pm.test("location", () => { pm.expect([...pm.execution.location]).to.eql(["Shop", "Users", "Get user"]); pm.expect(pm.execution.location.current).to.equal("Get user"); });
pm.test("skip", () => pm.expect(() => pm.execution.skipRequest()).to.throw("only works in a pre-request script"));
pm.test("run", async () => {
    const r = await pm.execution.runRequest("abc", { variables: { a: 1 } });
    pm.expect(r.json()).to.eql({ id: "abc", variables: { a: 1 } });
    pm.expect(r.code).to.equal(201);
    let e; try { await pm.execution.runRequest("missing"); } catch (x) { e = x; }
    pm.expect(e.message).to.equal("not found: request");
});
pm.execution.setNextRequest("Other");
"#,
    ))
    .await;
    passed(&out);
    assert_eq!(out.next_request, Some(Some("Other".into())));
    assert_eq!(
        run(post("postman.setNextRequest(null)")).await.next_request,
        Some(None)
    );
    assert_eq!(run(post("1")).await.next_request, None);

    let out = run(pre("pm.test('a', () => {}); try { pm.execution.skipRequest(); } finally { pm.test('b', () => {}); } console.log('after')")).await;
    assert!(out.skip && out.error.is_none(), "{:?}", out.error);
    assert_eq!(tests(&out), ["a: ok"]);
    assert!(out.logs.is_empty());
}

#[tokio::test]
async fn cookies_of_the_address_and_the_jar() {
    let bridge = FakeBridge {
        jar: vec![cookie("a", "1"), cookie("b", "x%20y")].into(),
        ..FakeBridge::default()
    };
    let out = run_with(
        &post(
            r#"
pm.test("list", () => {
    pm.expect(pm.cookies.get("a")).to.equal("1");
    pm.expect(pm.cookies.has("nope")).to.be.false;
    pm.expect(pm.cookies.toObject()).to.eql({ a: "1", b: "x y" });
    pm.expect(postman.getResponseCookie("a").value).to.equal("1");
    pm.expect(responseCookies.count()).to.equal(2);
});
const jar = pm.cookies.jar();
const url = "https://api.test";
pm.test("promises", async () => {
    pm.expect(await jar.get(url, "a")).to.equal("1");
    pm.expect(await jar.get(url, "zz")).to.equal(null);
    await jar.set(url, "c", "3");
    await jar.set(url, { name: "d", value: "4", httpOnly: true, maxAge: 60, path: "/x" });
    await jar.set(url, "e=5; Path=/; Secure; SameSite=Lax");
    await jar.unset(url, "a");
    pm.expect((await jar.getAll(url)).map((c) => c.name)).to.eql(["b", "c", "d", "e"]);
});
pm.test("callbacks", (done) => {
    jar.get(url, "b", (err, value) => { pm.expect(err).to.equal(null); pm.expect(value).to.equal("x y");
        jar.getAll(url, (err, list) => { pm.expect(list.count()).to.be.above(0); done(); }); });
});
pm.test("bad", async () => { let e; try { await jar.get(null, "a"); } catch (x) { e = x; } pm.expect(e.message).to.include("valid url"); });
"#,
        ),
        &bridge,
    )
    .await;
    passed(&out);
    let jar = bridge.jar.lock().unwrap().clone();
    let get = |name: &str| jar.iter().find(|c| c.name == name).unwrap().clone();
    assert!(get("d").http_only && get("d").expires.is_some() && get("d").path == "/x");
    assert!(get("e").secure && get("e").host_only && get("e").same_site.as_deref() == Some("Lax"));
    assert!(get("c").expires.is_none());

    let bridge = FakeBridge::default();
    let out = run_with(&pre("await pm.cookies.jar().clear('https://a.test'); pm.test('empty', () => pm.expect(pm.cookies.count()).to.equal(0))"), &bridge).await;
    passed(&out);
}

#[tokio::test]
async fn what_is_not_supported_says_its_name() {
    let out = run(post(
        r#"
const fails = (name, f, text) => pm.test(name, async () => { let e; try { await f(); } catch (x) { e = x; } pm.expect(String(e?.message)).to.include(text); });
fails("unknown", () => pm.potato, "pm.potato is not supported");
fails("unknown call", () => pm.potato("x"), "pm.potato is not supported");
fails("execution", () => pm.execution.potato, "pm.execution.potato is not supported");
fails("require", () => pm.require("npm:lodash"), "pm.require is not supported");
fails("mock", () => pm.mock, "pm.mock is not supported");
fails("datasets", () => pm.datasets("x"), "pm.datasets is not supported");
fails("state", () => pm.state.get("x"), "pm.state is not supported");
fails("message", () => pm.message, "pm.message is not supported");
fails("vault set", () => pm.vault.set("a", "b"), "pm.vault.set is not supported");
fails("vault unset", () => pm.vault.unset("a"), "pm.vault.unset is not supported");
fails("old", () => postman.potato, "postman.potato is not supported");
fails("package", () => require("npm:left-pad"), "are not supported");
"#,
    ))
    .await;
    passed(&out);
    assert_eq!(out.tests.len(), 12);
}

#[tokio::test]
async fn the_api_from_before_pm() {
    let mut script = post(
        r#"
tests["code"] = responseCode.code === 200;
tests["name"] = responseCode.name === "OK";
tests["body"] = JSON.parse(responseBody).name === "Ana";
tests["bad"] = 0;
tests["header"] = postman.getResponseHeader("x-id") === "abc" && responseHeaders["X-Id"] === "abc";
tests["time"] = responseTime < 100;
tests["request"] = request.method === "POST" && request.headers.accept === "application/json" && request.name === "Get user";
tests["form"] = _.isEqual(request.data, { a: ["1", "2"], b: "3" });
tests["old lodash"] = _.contains([1, 2], 2) && _.pluck([{ a: 1 }], "a")[0] === 1;
tests["environment"] = environment.host === "api.test" && globals.who === "global";
postman.setEnvironmentVariable("made", 12);
tests["copy"] = environment.made === "12" && postman.getEnvironmentVariable("made") === "12";
postman.setGlobalVariable("g", "1");
postman.clearGlobalVariable("who");
tests["global"] = postman.getGlobalVariable("g") === "1" && globals.who === undefined;
tests["xml"] = xml2Json("<a><b x='1'>t</b></a>").a.b._ === "t";
tests["hash"] = CryptoJS.HmacSHA256("m", "k").toString() === "f8c2bb87c17608c9038eab4e92ef2775e42629c939d6fd3390d42f80af6bb712" || CryptoJS.MD5("a").toString() === "0cc175b9c0f1b6a831c399e269772661";
tests["tv4"] = tv4.validate({ a: 1 }, { required: ["a"] }) && !tv4.validate({}, { required: ["a"] });
tests["cheerio"] = cheerio.load("<p class=x>hi</p>")("p.x").text() === "hi";
"#,
    );
    script.request.method = "POST".into();
    script.request.body = ScriptBody::Urlencoded {
        urlencoded: vec![header("a", "1"), header("a", "2"), header("b", "3")],
    };
    let out = run(script).await;
    assert!(out.error.is_none(), "{:?}", out.error);
    let failed: Vec<_> = tests(&out)
        .into_iter()
        .filter(|t| !t.ends_with(": ok"))
        .collect();
    assert_eq!(failed, ["bad: expected 0 to be truthy"]);
    assert_eq!(out.tests.len(), 16);
}

#[tokio::test]
async fn the_visualizer_gives_html() {
    let out = run(post("pm.visualizer.set('<b>{{name}}</b>{{#each tags}}<i>{{this}}</i>{{/each}}{{{raw}}}', { ...pm.response.json(), name: '<Ana>', raw: '<hr>' })")).await;
    assert_eq!(
        out.visualizer.as_deref(),
        Some("<b>&lt;Ana&gt;</b><i>a</i><i>b</i><hr>"),
        "{:?}",
        out.error
    );
    let out = run(post("pm.visualizer.set('x'); pm.visualizer.clear()")).await;
    assert_eq!(out.visualizer, None);
    let out = run(post("pm.visualizer.set('{{#if}}')")).await;
    assert!(out.error.is_some());
}

#[tokio::test]
async fn the_console() {
    let out = run(pre(
        r#"
console.log("a", 1, true, null, undefined, [1, "x"], { a: { b: 2 }, "c-d": 'q"s' });
console.warn(new Map([["k", { v: 1 }]]), new Set([1]), /x/g, new Date(0), 10n, Symbol("s"), function f() {}, class A {}, () => {});
console.error(new TypeError("bad"));
console.info(new Uint8Array([1, 2]), Buffer.from("a"), new ArrayBuffer(2), Promise.resolve());
const o = { n: 1 }; o.self = o; console.debug(o);
console.log("\ud800");
console.log();
"#,
    ))
    .await;
    assert!(out.error.is_none(), "{:?}", out.error);
    let lines: Vec<_> = out
        .logs
        .iter()
        .map(|l| format!("{:?} {}", l.level, l.text))
        .collect();
    assert_eq!(
        lines,
        [
            "Log a 1 true null undefined [ 1, 'x' ] { a: { b: 2 }, 'c-d': 'q\"s' }",
            "Warn Map(1) { 'k' => { v: 1 } } Set(1) { 1 } /x/g 1970-01-01T00:00:00.000Z 10n Symbol(s) [Function: f] [class: A] [Function (anonymous)]",
            "Error TypeError: bad\n    at <anonymous> (script:4:19)",
            "Info Uint8Array(2) [ 1, 2 ] <Buffer 61> ArrayBuffer { byteLength: 2 } Promise {}",
            "Debug { n: 1, self: [Circular] }",
            "Log \u{fffd}",
            "Log ",
        ]
    );
    assert!(out.logs[0].at > 1_700_000_000_000);
}

#[tokio::test]
async fn errors_point_at_the_line_of_the_user() {
    let cases = [
        ("throw new Error('x')", "Error: x", Some((1, 11))),
        (
            "\n\n  nope();",
            "ReferenceError: nope is not defined",
            Some((3, 3)),
        ),
        ("const a = 1;\nlet b = ;\n", "SyntaxError: ", Some((2, 9))),
        (
            "const a = 1;\nif (a) {\n  a();",
            "SyntaxError: ",
            Some((3, 7)),
        ),
        (
            "await null;\nawait (async () => {\n  await null;\n  throw new RangeError('late');\n})();",
            "RangeError: late",
            Some((4, 13)),
        ),
        (
            "setTimeout(() => {\n  null.x;\n}, 1)",
            "TypeError: ",
            Some((2, 3)),
        ),
        (
            "\nPromise.reject(new Error('alone'));",
            "Error: alone",
            Some((2, 20)),
        ),
        (
            "pm.sendRequest('https://api.test/a', () => {\n  throw new Error('in callback');\n});",
            "Error: in callback",
            Some((2, 13)),
        ),
        (
            "\n[1].forEach(() => pm.expect(1).to.equal(2));",
            "AssertionError: expected 1 to equal 2",
            Some((2, 35)),
        ),
        ("\n  JSON.parse('{');", "SyntaxError: ", Some((2, 8))),
        ("throw 'text'", "text", None),
        ("throw { code: 1 }", "{ code: 1 }", None),
        (
            "await new Promise(() => {})",
            "the script waits for a promise that never settles",
            None,
        ),
        ("const é = 'ç'; é.x.y", "TypeError: ", Some((1, 18))),
    ];
    let mut wrong = Vec::new();
    for (source, message, place) in cases {
        let out = run(pre(source)).await;
        let e = out.error.unwrap_or_else(|| panic!("no error: {source}"));
        assert!(e.message.starts_with(message), "{source}: {}", e.message);
        if e.line.zip(e.column) != place {
            wrong.push(format!(
                "{source}: {} {:?}",
                e.message,
                e.line.zip(e.column)
            ));
        }
        assert_eq!(
            (e.stage, e.origin.as_str()),
            (ApiScriptStage::PreRequest, "Get user")
        );
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[tokio::test]
async fn javascript_as_people_write_it() {
    let out = run(pre(
        r#"
if (pm.info.iteration !== 1) { return; }
implicit = 5;
var tests2 = [];
const wait = (ms) => new Promise((r) => setTimeout(r, ms));
const order = [];
setTimeout((a, b) => order.push(a + b), 20, "t", 20);
const every = setInterval(() => { order.push("i"); if (order.filter((x) => x === "i").length === 3) clearInterval(every); }, 1);
clearTimeout(setTimeout(() => order.push("never"), 1));
setImmediate(() => order.push("now"));
queueMicrotask(() => order.push("micro"));
await wait(60);
pm.test("order", () => { pm.expect(order[0]).to.equal("micro"); pm.expect(order[1]).to.equal("now"); pm.expect(order).to.include("t20").and.not.include("never"); });
pm.test("globals", () => pm.expect(implicit).to.equal(5));
pm.test("syntax", () => { pm.expect({ a: { b: 1 } }?.a?.b ?? 2).to.equal(1); pm.expect([..."ab"].at(-1)).to.equal("b"); pm.expect("a-b".replaceAll("-", "")).to.equal("ab"); pm.expect(1_000n ** 2n).to.equal(1000000n); });
pm.test("numbers", () => { pm.expect((1234567.891).toLocaleString()).to.equal("1,234,567.891"); pm.expect((-0.5).toLocaleString("en-US", { minimumFractionDigits: 2 })).to.equal("-0.50"); });
return "ignored";
"#,
    ))
    .await;
    passed(&out);
}

#[tokio::test]
async fn sessions_are_reused_and_can_be_parallel() {
    let run_many = |n: usize| async move {
        let mut session = host().session();
        for i in 0..5 {
            let source = format!(
                "pm.test('{n} {i}', () => pm.expect(typeof before).to.equal('undefined')); before = 1;"
            );
            let out = session
                .run(
                    &pre(&source),
                    &FakeBridge::default(),
                    &limits(),
                    &CancellationToken::new(),
                )
                .await;
            passed(&out);
            assert_eq!(out.tests[0].name, format!("{n} {i}"));
        }
    };
    tokio::time::timeout(
        Duration::from_secs(30),
        futures::future::join_all((0..4).map(run_many)),
    )
    .await
    .unwrap();
}

#[tokio::test]
async fn the_list_for_the_editor_matches_the_real_objects() {
    let list: Vec<serde_json::Value> =
        serde_json::from_str(include_str!("../js/api.json")).unwrap();
    for (stage, make) in [("preRequest", pre as fn(&str) -> ScriptRun), ("test", post)] {
        let here: Vec<_> = list
            .iter()
            .filter(|e| e["stage"].is_null() || e["stage"] == stage)
            .collect();
        assert!(here.len() > 100);
        let source = format!(
            r#"
const kinds = {{ function: (v) => typeof v === "function", object: (v) => v !== null && ["object", "function"].includes(typeof v), property: () => true }};
const isChain = (p) => p.includes(".to.") || p.endsWith(".to");
for (const {{ path, kind, signature, doc }} of {}) {{
    pm.test(path, () => {{
        const keys = path.split(".");
        const name = keys.pop();
        const parent = keys.reduce((o, k) => o[k], globalThis);
        const value = isChain(path) ? parent[name] : name in parent ? parent[name] : pm.expect.fail("does not exist");
        if (!kinds[kind](value)) throw new Error("is a " + typeof value);
        if ((kind === "function") !== (typeof signature === "string")) throw new Error("signature");
        if (!doc.endsWith(".")) throw new Error("doc");
    }});
}}
// Everything `pm` has is in the list.
const paths = new Set({}.map((e) => e.path));
pm.test("complete", () => {{
    const missing = Object.keys(pm).filter((k) => !["require", "mock", "datasets", "state", "message"].includes(k) && !paths.has("pm." + k));
    pm.expect(missing).to.eql(pm.response ? [] : ["response"]);
}});
"#,
            serde_json::to_string(&here).unwrap(),
            serde_json::to_string(&here).unwrap(),
        );
        let mut script = make(&source);
        script.request.auth = serde_json::json!({ "type": "bearer", "bearer": [] });
        script.request.body = ScriptBody::Raw {
            raw: "x".into(),
            language: String::new(),
        };
        passed(&run(script).await);
    }
}

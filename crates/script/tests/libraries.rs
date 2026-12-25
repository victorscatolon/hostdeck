//! `require`, the web platform and `crypto`, as scripts use them.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod common;
use common::*;

#[tokio::test]
async fn libraries_of_postman() {
    let out = run(pre(
        r##"
pm.test("lodash", () => { const _ = require("lodash"); pm.expect(_.groupBy([1.2, 1.8, 2], Math.floor)).to.eql({ 1: [1.2, 1.8], 2: [2] }); pm.expect(_.template("a<%= b %>")({ b: 1 })).to.equal("a1"); });
pm.test("moment", () => {
    const moment = require("moment");
    pm.expect(moment.utc("2026-12-24T10:00:00Z").add(8, "days").format("YYYY-MM-DD dddd HH:mm")).to.equal("2027-01-01 Friday 10:00");
    pm.expect(moment("2026-02-30", "YYYY-MM-DD", true).isValid()).to.be.false;
    pm.expect(moment.duration(90, "minutes").humanize()).to.equal("2 hours");
    pm.expect(moment("2026-01-02 03:04").toDate().getHours()).to.equal(3);
    pm.expect(moment.utc(0).toISOString()).to.equal("1970-01-01T00:00:00.000Z");
});
pm.test("ajv", () => {
    const Ajv = require("ajv");
    const ajv = new Ajv({ allErrors: true });
    const valid = ajv.compile({ type: "object", properties: { mail: { type: "string", format: "email" }, n: { minimum: 3 } } });
    pm.expect(valid({ mail: "a@b.co", n: 4 })).to.be.true;
    pm.expect(valid({ mail: "no", n: 1 })).to.be.false;
    pm.expect(valid.errors.length).to.equal(2);
});
pm.test("uuid", () => { const uuid = require("uuid"); pm.expect(uuid.v4()).to.match(/^[0-9a-f]{8}-[0-9a-f]{4}-4/); pm.expect(uuid()).to.not.equal(uuid()); pm.expect(uuid.validate(uuid.v4())).to.be.true; });
pm.test("cheerio", () => { const $ = require("cheerio").load("<ul><li class='a'>1</li><li>2</li></ul>"); pm.expect($("li").map((i, e) => $(e).text()).get()).to.eql(["1", "2"]); $("li.a").attr("id", "x"); pm.expect($.html()).to.include('<li class="a" id="x">'); });
pm.test("csv", () => pm.expect(require("csv-parse/lib/sync")('a,b\n1,"x,y"\n', { columns: true })).to.eql([{ a: "1", b: "x,y" }]));
pm.test("csv, options of 1.x", () => {
    const parse = require("csv-parse/lib/sync");
    pm.expect(parse("a|1.5|-3", { rowDelimiter: "|", auto_parse: true })).to.eql([["a"], [1.5], [-3]]);
    pm.expect(parse('a,b\nx"y,1\n', { relax: true })).to.eql([["a", "b"], ['x"y', "1"]]);
    pm.expect(parse("k,v\nx,1\ny,2\n", { columns: true, objname: "k" })).to.eql({ x: { k: "x", v: "1" }, y: { k: "y", v: "2" } });
    pm.expect(parse("a,b\n1,2\n3,4\n", { columns: true, from: 2 })).to.eql([{ a: "3", b: "4" }]);
    pm.expect(parse("a,b\n1,2\n", { columns: ["x", false], raw: true })[1]).to.eql({ raw: "1,2\n", row: { x: "1" } });
    pm.expect(parse(Buffer.from("\ufeffa,b\r\n1,2\r\n\r\n"), { columns: true })).to.eql([{ a: "1", b: "2" }, { a: "" }]);
    pm.expect(() => parse("a,b\n1\n", { columns: true })).to.throw("Number of columns on line 2 does not match header");
});
pm.test("xml2js", async () => {
    const xml2js = require("xml2js");
    let parsed; xml2js.parseString("<a x='1'><b>t</b></a>", (e, r) => { parsed = r; });
    pm.expect(parsed).to.eql({ a: { $: { x: "1" }, b: ["t"] } });
    pm.expect((await xml2js.parseStringPromise("<a/>")).a).to.equal("");
    pm.expect(new xml2js.Builder({ headless: true }).buildObject({ a: { b: 1 } })).to.include("<b>1</b>");
    pm.expect(await new Promise((r) => xml2js.parseString("<a><b></a>", (e) => r(String(e))))).to.include("Unexpected close tag");
});
pm.test("sdk", () => {
    const sdk = require("postman-collection");
    pm.expect(new sdk.Url("https://a.b:8/c?d=1#e").getPathWithQuery()).to.equal("/c?d=1");
    pm.expect(new sdk.Collection({ item: [{ name: "x", request: "https://a.b" }] }).items.one("x") === undefined).to.be.a("boolean");
    pm.expect(sdk.Property.replaceSubstitutions("{{$randomInt}}", {})).to.match(/^\d+$/);
});
pm.test("crypto-js", () => {
    const C = require("crypto-js");
    pm.expect(C.SHA256("a").toString()).to.equal("ca978112ca1bbdcafac231b39a23dc4da786eff8147c4e72b9807785afee48bb");
    pm.expect(C.enc.Base64.stringify(C.HmacSHA1("m", "k"))).to.equal("dytxyKKZfnaL4B2XEeSk80ok7zM=");
    const key = C.enc.Utf8.parse("0123456789abcdef");
    const out = C.AES.encrypt("text", key, { iv: key, mode: C.mode.CBC, padding: C.pad.Pkcs7 }).toString();
    pm.expect(C.AES.decrypt(out, key, { iv: key }).toString(C.enc.Utf8)).to.equal("text");
});
pm.test("tv4", () => { const tv4 = require("tv4"); pm.expect(tv4.validate(1, { type: "string" })).to.be.false; pm.expect(tv4.error.message).to.include("Invalid type"); });
pm.test("same chai", () => pm.expect(require("chai").expect).to.equal(pm.expect));
pm.test("atob", () => { pm.expect(require("atob")("YQ==")).to.equal("a"); pm.expect(require("btoa")("a")).to.equal("YQ=="); });
pm.test("same module", () => pm.expect(require("lodash")).to.equal(require("lodash")));
"##,
    ))
    .await;
    passed(&out);
    assert_eq!(out.tests.len(), 14);
}

/// Both keep an old interface over fixed code: `lodash` 3 is in `vendor`, and `cheerio` 0.22 uses a current `css-select`.
#[tokio::test]
async fn old_libraries_without_their_flaws() {
    let out = run(pre(
        r##"
const clean = () => { const dirty = "zz" in {}; delete Object.prototype.zz; pm.expect(dirty).to.be.false; };
pm.test("merge", () => {
    for (const text of ['{"__proto__":{"zz":1}}', '{"constructor":{"prototype":{"zz":1}}}', '{"a":{"__proto__":{"zz":1}}}']) {
        _.merge({ a: {} }, JSON.parse(text)); clean();
        _.defaultsDeep({ a: {} }, JSON.parse(text)); clean();
    }
    pm.expect(_.merge({ a: { b: 1 } }, { a: { c: [1, { d: 2 }] } })).to.eql({ a: { b: 1, c: [1, { d: 2 }] } });
    pm.expect(_.defaultsDeep({ a: { b: 1 } }, { a: { b: 2, c: 3 } })).to.eql({ a: { b: 1, c: 3 } });
});
pm.test("set", () => {
    for (const path of ["__proto__.zz", "constructor.prototype.zz", [["__proto__"], "zz"]]) { _.set({}, path, 1); clean(); }
    pm.expect(_.set({}, "a[0].b", 1)).to.eql({ a: [{ b: 1 }] });
});
pm.test("template", () => {
    pm.expect(() => _.template("", { variable: "a=Object.prototype.zz=1" })()).to.throw("Invalid `variable`");
    _.template("", { sourceURL: "x\nObject.prototype.zz=1//" })({}); clean();
    pm.expect(_.template("<%= d.a %>", { variable: "d" })({ a: 2 })).to.equal("2");
});
pm.test("selectors", () => {
    const $ = cheerio.load("<div id=a style='top:1px;left:2px'><p>One <b>x</b></p><p class=c>Two</p><ul><li>1<li>2<li>3</ul></div>");
    const text = (s) => $(s).map((i, e) => $(e).text()).get();
    pm.expect(text("li:nth-child(2n+1)")).to.eql(["1", "3"]);
    pm.expect(text("p:has(b), p:contains(Two)")).to.eql(["One x", "Two"]);
    pm.expect(text("#a > p:not(.c)")).to.eql(["One x"]);
    pm.expect($("li").filter(":last-child").text()).to.equal("3");
    pm.expect($("b").closest("div").attr("id")).to.equal("a");
    pm.expect($("p").is(".c")).to.be.true;
    pm.expect($("#a").css(["top"])).to.eql({ top: "1px" });
});
"##,
    ))
    .await;
    passed(&out);
    assert_eq!(out.tests.len(), 4);
}

#[tokio::test]
async fn modules_of_node() {
    let out = run(pre(
        r##"
pm.test("path", () => pm.expect(require("path").join("/a", "../b", "c.txt")).to.equal("/b/c.txt"));
pm.test("assert", () => { const assert = require("assert"); assert.strictEqual(1, 1); pm.expect(() => assert.deepStrictEqual({ a: 1 }, { a: 2 })).to.throw(); pm.expect(() => assert(false, "no")).to.throw("no"); });
pm.test("buffer", () => { const { Buffer: B } = require("buffer"); pm.expect(B).to.equal(Buffer); pm.expect(Buffer.from("héllo").toString("base64")).to.equal("aMOpbGxv"); pm.expect(Buffer.from("ff00", "hex").readUInt16BE(0)).to.equal(65280); });
pm.test("util", () => { const util = require("util"); pm.expect(util.format("%s-%d-%j", "a", 1, { b: 2 })).to.equal('a-1-{"b":2}'); pm.expect(util.inspect({ a: [1] })).to.equal("{ a: [ 1 ] }"); });
pm.test("util.promisify", async () => pm.expect(await require("util").promisify((x, cb) => cb(null, x + 1))(1)).to.equal(2));
pm.test("url", () => { const url = require("url"); pm.expect(url.parse("http://u:p@a.b:8/c?d=1#e", true).query.d).to.equal("1"); pm.expect(url.resolve("http://a.b/c/", "d")).to.equal("http://a.b/c/d"); });
pm.test("punycode", () => pm.expect(require("punycode").toASCII("mañana.com")).to.equal("xn--maana-pta.com"));
pm.test("querystring", () => { const q = require("querystring"); pm.expect(q.stringify({ a: [1, 2], b: "x y" })).to.equal("a=1&a=2&b=x%20y"); pm.expect(q.parse("a=1&a=2").a).to.eql(["1", "2"]); });
pm.test("string_decoder", () => { const { StringDecoder } = require("string_decoder"); const d = new StringDecoder("utf8"); pm.expect(d.write(Buffer.from([0xc3])) + d.write(Buffer.from([0xa9]))).to.equal("é"); });
pm.test("events", (done) => { const E = require("events"); const e = new E(); e.once("x", (v) => { pm.expect(v).to.equal(1); done(); }); e.emit("x", 1); });
pm.test("stream", async () => { const { Readable, Transform } = require("stream"); const up = new Transform({ transform(c, _, cb) { cb(null, String(c).toUpperCase()); } }); let text = ""; const r = new Readable({ read() {} }); r.pipe(up); up.on("data", (c) => (text += c)); r.push("ab"); r.push(null); await new Promise((f) => up.on("end", f)); pm.expect(text).to.equal("AB"); });
pm.test("timers", (done) => require("timers").setTimeout(done, 1));
pm.test("node:", () => pm.expect(require("node:path")).to.equal(require("path")));
"##,
    ))
    .await;
    passed(&out);
    assert_eq!(out.tests.len(), 13);
}

#[tokio::test]
async fn the_web_platform() {
    let out = run(pre(
        r##"
pm.test("URL", () => {
    const u = new URL("../x?a=1&b=2#h", "https://us:pw@Example.com:8443/p/q/");
    pm.expect(u.href).to.equal("https://us:pw@example.com:8443/p/x?a=1&b=2#h");
    pm.expect([u.origin, u.host, u.port, u.pathname, u.search, u.hash, u.username]).to.eql(["https://example.com:8443", "example.com:8443", "8443", "/p/x", "?a=1&b=2", "#h", "us"]);
    u.searchParams.append("c", "d e&"); u.searchParams.delete("a");
    pm.expect(u.search).to.equal("?b=2&c=d+e%26");
    u.search = "?z=1"; pm.expect(u.searchParams.get("z")).to.equal("1");
    u.port = "443"; u.pathname = "/ç"; pm.expect(u.href).to.equal("https://us:pw@example.com/%C3%A7?z=1#h");
    pm.expect(JSON.stringify({ u })).to.include('"u":"https:');
    pm.expect(() => new URL("nope")).to.throw(TypeError, "Invalid URL");
    pm.expect(URL.canParse("nope")).to.be.false;
});
pm.test("URLSearchParams", () => {
    const p = new URLSearchParams("?a=1&a=2&b=%C3%A9+x&bad=%zz");
    pm.expect(p.getAll("a")).to.eql(["1", "2"]); pm.expect(p.get("b")).to.equal("é x"); pm.expect(p.get("bad")).to.equal("%zz"); pm.expect(p.get("no")).to.equal(null);
    p.set("a", "9"); pm.expect([...p.keys()]).to.eql(["a", "b", "bad"]);
    pm.expect(new URLSearchParams({ q: "é", r: "*-._~" }).toString()).to.equal("q=%C3%A9&r=*-._%7E");
    pm.expect(Object.fromEntries(new URLSearchParams([["a", "1"]]))).to.eql({ a: "1" });
    pm.expect(p.size).to.equal(3);
});
pm.test("text", () => {
    const bytes = new TextEncoder().encode("é€😀");
    pm.expect([...bytes]).to.eql([195, 169, 226, 130, 172, 240, 159, 152, 128]);
    pm.expect(new TextDecoder().decode(bytes)).to.equal("é€😀");
    pm.expect(new TextDecoder("latin1").decode(new Uint8Array([233]))).to.equal("é");
    pm.expect(new TextDecoder("utf-16le").decode(new Uint8Array([233, 0]).buffer)).to.equal("é");
    pm.expect(() => new TextDecoder("utf-8", { fatal: true }).decode(new Uint8Array([255]))).to.throw(TypeError);
    pm.expect(() => new TextDecoder("nope")).to.throw(RangeError);
});
pm.test("base64", () => { pm.expect(btoa("\xff\x00")).to.equal("/wA="); pm.expect(atob(" /w A= ")).to.equal("\xff\x00"); pm.expect(atob("YWI")).to.equal("ab"); pm.expect(() => btoa("€")).to.throw(); pm.expect(() => atob("a")).to.throw(); });
pm.test("structuredClone", () => {
    const o = { d: new Date(5), m: new Map([[1, { a: [1] }]]), s: new Set([1]), b: new Uint8Array([1, 2]), e: new TypeError("x") }; o.self = o;
    const c = structuredClone(o);
    pm.expect(c.self).to.equal(c); pm.expect(c.m.get(1)).to.eql({ a: [1] }); pm.expect(c.m.get(1)).to.not.equal(o.m.get(1)); pm.expect(c.d.getTime()).to.equal(5); pm.expect([...c.b]).to.eql([1, 2]); pm.expect(c.e).to.be.an.instanceof(TypeError);
    pm.expect(() => structuredClone(() => {})).to.throw();
});
pm.test("AbortController", async () => { const a = new AbortController(); let n = 0; a.signal.addEventListener("abort", () => n++); a.abort(); a.abort(); pm.expect(n).to.equal(1); pm.expect(a.signal.aborted).to.be.true; pm.expect(() => a.signal.throwIfAborted()).to.throw(); const t = AbortSignal.timeout(1); await new Promise((r) => (t.onabort = r)); pm.expect(t.reason.name).to.equal("TimeoutError"); });
pm.test("Blob", async () => { const b = new Blob(["a", new Uint8Array([98])], { type: "text/plain" }); pm.expect(b.size).to.equal(2); pm.expect(await b.text()).to.equal("ab"); });
"##,
    ))
    .await;
    passed(&out);
    assert_eq!(out.tests.len(), 7);
}

/// The values were made by Web Crypto in Node.
#[tokio::test]
async fn web_crypto() {
    let fixture = include_str!("fixtures/crypto.json");
    let source = format!("const known = {fixture};")
        + r#"
const s = crypto.subtle, hex = (b) => Buffer.from(b).toString("hex"), bin = (t) => Buffer.from(t, "base64"), text = (t) => new TextEncoder().encode(t);
const msg = text("message");
pm.test("digest", async () => { for (const [name, value] of Object.entries(known.digest)) pm.expect(hex(await s.digest(name, msg))).to.equal(value); pm.expect(hex(await s.digest({ name: "sha-256" }, msg.buffer))).to.equal(known.digest["SHA-256"]); });
pm.test("hmac", async () => {
    const key = await s.importKey("raw", text("key"), { name: "HMAC", hash: "SHA-256" }, false, ["sign", "verify"]);
    const signature = await s.sign("HMAC", key, msg);
    pm.expect(hex(signature)).to.equal(known.hmac);
    pm.expect(await s.verify("HMAC", key, signature, msg)).to.be.true;
    pm.expect(await s.verify("HMAC", key, signature, text("other"))).to.be.false;
});
pm.test("aes", async () => {
    const iv = new Uint8Array(16).fill(7);
    for (const [name, length, value] of [["AES-CBC", 16, known.cbc], ["AES-GCM", 32, known.gcm]]) {
        const key = await s.importKey("raw", new Uint8Array(length).fill(1), name, false, ["encrypt", "decrypt"]);
        const alg = { name, iv: name === "AES-GCM" ? iv.slice(0, 12) : iv, additionalData: text("aad") };
        const data = await s.encrypt(alg, key, msg);
        pm.expect(hex(data)).to.equal(value);
        pm.expect(Buffer.from(await s.decrypt(alg, key, data)).toString()).to.equal("message");
        let e; try { await s.decrypt({ ...alg, additionalData: text("x"), iv: new Uint8Array(12) }, key, data); } catch (x) { e = x; }
        pm.expect(e.name).to.equal("OperationError");
    }
});
pm.test("pbkdf2", async () => {
    const key = await s.importKey("raw", text("password"), "PBKDF2", false, ["deriveBits", "deriveKey"]);
    const alg = { name: "PBKDF2", hash: "SHA-256", salt: text("salt"), iterations: 1000 };
    pm.expect(hex(await s.deriveBits(alg, key, 256))).to.equal(known.pbkdf2);
    pm.expect(hex(await s.exportKey("raw", await s.deriveKey(alg, key, { name: "AES-CBC", length: 256 }, true, ["encrypt"])))).to.equal(known.pbkdf2);
});
for (const id of ["rsa", "pss", "P-256", "P-384", "P-521"]) pm.test(id, async () => {
    const { importing, sign, pkcs8, spki, jwk, publicJwk, signature } = known[id];
    const publics = [await s.importKey("spki", bin(spki), importing, true, ["verify"]), await s.importKey("jwk", publicJwk, importing, true, ["verify"])];
    const privates = [await s.importKey("pkcs8", bin(pkcs8), importing, false, ["sign"]), await s.importKey("jwk", jwk, importing, false, ["sign"])];
    for (const key of publics) {
        pm.expect(await s.verify(sign, key, bin(signature), msg)).to.be.true;
        pm.expect(await s.verify(sign, key, bin(signature), text("other"))).to.be.false;
        for (const secret of privates) pm.expect(await s.verify(sign, key, await s.sign(sign, secret, msg), msg)).to.be.true;
    }
});
pm.test("rules", async () => {
    const fails = async (f) => { try { await f(); } catch (e) { return e.name; } };
    const key = await s.generateKey({ name: "HMAC", hash: "SHA-512" }, false, ["sign"]);
    pm.expect(await fails(() => s.verify("HMAC", key, msg, msg))).to.equal("InvalidAccessError");
    pm.expect(await fails(() => s.exportKey("raw", key))).to.equal("InvalidAccessError");
    pm.expect(await fails(() => s.digest("MD5", msg))).to.equal("NotSupportedError");
    pm.expect(await fails(() => s.importKey("raw", new Uint8Array(5), "AES-CBC", false, []))).to.equal("DataError");
    pm.expect(await fails(() => s.generateKey({ name: "ECDSA", namedCurve: "P-256" }, false, []))).to.equal("NotSupportedError");
});
pm.test("random", () => { pm.expect(crypto.getRandomValues(new Uint32Array(4)).some(Boolean)).to.be.true; pm.expect(crypto.randomUUID()).to.have.lengthOf(36); pm.expect(() => crypto.getRandomValues(new Uint8Array(65537))).to.throw(); });
"#;
    let out = run(pre(&source)).await;
    passed(&out);
    assert_eq!(out.tests.len(), 11);
}

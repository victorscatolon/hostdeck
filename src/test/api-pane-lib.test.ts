import { describe, expect, it } from "vitest";
import type { ApiFolder } from "@/ipc/bindings/ApiFolder";
import type { ApiParam } from "@/ipc/bindings/ApiParam";
import type { ApiRequestMeta } from "@/ipc/bindings/ApiRequestMeta";
import type { ApiVisibleVariable } from "@/ipc/bindings/ApiVisibleVariable";
import { AUTH_FIELDS, inheritedAuth, visibleFields } from "@/lib/api/auth";
import { fromBulk, pastedRows, toBulk } from "@/lib/api/bulk";
import { newApiFolder } from "@/lib/api/collections/defaults";
import { fillFrom, kindOfUrl, looksLikeCurl } from "@/lib/api/curl";
import { emptyParam, newApiAuth, newApiRequest, newApiValue } from "@/lib/api/defaults";
import { changedFields, equal, fieldText, withoutTyped } from "@/lib/api/equal";
import { formatJson, formatXml } from "@/lib/api/format";
import { automaticHeaders, headerValues } from "@/lib/api/headers";
import { isMethod, methodLabel } from "@/lib/api/method";
import { groupMembers, membersAt } from "@/lib/api/pm-completion";
import { bodyKind, exampleResult, fileName, statusKey, statusTone, timingBars } from "@/lib/api/response";
import { DEFAULT_SETTINGS, inheritedSettings } from "@/lib/api/settings";
import { canMoveInto, dropPlace, levels, treeRows } from "@/lib/api/tree";
import { joinUrl, mergeQuery, pathNames, shortUrl, splitUrl, syncPathVars } from "@/lib/api/url";
import { findVariable, insertVariable, matchVariables, variableAt, variablePieces, variableTokens } from "@/lib/api/variables";

const param = (key: string, value = "", more: Partial<ApiParam> = {}): ApiParam => ({ ...emptyParam(key, value), ...more });
const variable = (key: string, more: Partial<ApiVisibleVariable> = {}): ApiVisibleVariable => ({ key, value: "v", secret: false, scope: "collection", origin: "", local: false, dynamic: false, ...more });
const folder = (id: string, parentId: string | null, more: Partial<ApiFolder> = {}): ApiFolder => ({ ...newApiFolder("c", parentId), id, name: id, ...more });
const meta = (id: string, folderId: string | null, more: Partial<ApiRequestMeta> = {}) => ({ id, folderId, name: id, method: "GET", url: `/${id}`, kind: "http", sort: 0, examples: 0, ...more }) as ApiRequestMeta;

describe("address and parameters", () => {
  /** What typing an address does to the request. */
  const type = (text: string, before: ApiParam[] = []) => {
    const { url, query } = splitUrl(text);
    return { url, query: mergeQuery(before, query) };
  };
  it.each([
    "https://x.dev/a",
    "https://x.dev/a?b=1&c=2",
    "{{base}}/a?q={{a b}}&{{key}}={{value}}",
    "x?flag&other=1",
    "x?a=1&a=2",
    "x?a=b=c",
    "x?a=%20%26",
    "/r?next=https://y.dev/?z",
    "{{url?with=odd&chars#in}}/p?k={{v&w=1#z}}",
  ])("shows the same address again: %s", (text) => {
    const { url, query } = type(text);
    expect(joinUrl(url, query)).toBe(text);
  });
  it("a question mark or a hash inside a variable does not start the query", () => {
    expect(splitUrl("{{a?b#c}}/p?k=1")).toEqual({ url: "{{a?b#c}}/p", query: [{ key: "k", value: "1" }] });
  });
  it("a fragment stays out of the parameters", () => {
    expect(splitUrl("x?a=1#top").query).toEqual([{ key: "a", value: "1" }]);
    expect(splitUrl("x#top?a=1")).toEqual({ url: "x#top?a=1", query: [] });
  });
  it("protects only what would split the address, and never inside a variable", () => {
    expect(joinUrl("x", [param("a=b", "1&2#3 é")])).toBe("x?a%3Db=1%262%233 é");
    expect(joinUrl("x", [param("q", "{{a&b}}&")])).toBe("x?q={{a&b}}%26");
  });
  it("rows turned off or empty stay out of the address", () => {
    expect(joinUrl("x", [param("a", "1", { enabled: false }), param(""), param("b")])).toBe("x?b");
  });
  it("editing the address keeps descriptions and the rows turned off in their places", () => {
    const before = [param("a", "1", { description: "first" }), param("off", "x", { enabled: false }), param("b", "2", { description: "second" })];
    const after = type("x?a=1&b=25", before).query;
    expect(after.map((p) => [p.key, p.value, p.enabled, p.description])).toEqual([["a", "1", true, "first"], ["off", "x", false, ""], ["b", "25", true, "second"]]);
    expect(after[0]).toBe(before[0]);
  });
  it("renaming a parameter in the address keeps its description; removing one keeps the others", () => {
    const before = [param("a", "1", { description: "A" }), param("b", "2", { description: "B" }), param("c", "3", { description: "C" })];
    expect(type("x?a=1&bb=2&c=3", before).query[1]).toMatchObject({ key: "bb", description: "B" });
    expect(type("x?a=1&c=3", before).query.map((p) => p.description)).toEqual(["A", "C"]);
    expect(type("x?new=0&a=1&b=2&c=3", before).query.map((p) => p.description)).toEqual(["", "A", "B", "C"]);
  });
  it("a value typed in the table is not written twice when the address comes back", () => {
    const row = param("q", "a&b", { description: "d" });
    expect(type(joinUrl("x", [row]), [row]).query[0]).toBe(row);
  });
  it("finds path variables, but neither ports, nor the query, nor variables", () => {
    expect(pathNames("https://x.dev:8080/users/:id/posts/:post_id/:id?a=/:no")).toEqual(["id", "post_id"]);
    expect(pathNames("{{base/:x}}/:y#/:z")).toEqual(["y"]);
  });
  it("renaming a path variable keeps its value", () => {
    const now = syncPathVars([param("id", "7")], ["userId"]);
    expect(now).toMatchObject([{ key: "userId", value: "7" }]);
    expect(syncPathVars([param("a", "1"), param("b", "2")], ["b", "c", "d"]).map((p) => p.value)).toEqual(["2", "", ""]);
  });
  it("names a request by its path", () => {
    expect(shortUrl("https://x.dev/a?b=1")).toBe("/a?b=1");
    expect(shortUrl("{{base}}/a")).toBe("/a");
    expect(shortUrl("https://x.dev")).toBe("https://x.dev");
  });
});

describe("variables in text", () => {
  it("finds the names and leaves empty or broken braces alone", () => {
    expect(variableTokens("a {{ b }} {{}} {{c} {{d}}").map((v) => v.name)).toEqual(["b", "d"]);
    expect(variablePieces("x{{a}}y")).toEqual([{ text: "x", variable: null }, { text: "{{a}}", variable: "a" }, { text: "y", variable: null }]);
  });
  it("completes an open variable and does not repeat the closing braces", () => {
    const open = "u/{{ba";
    const spot = variableAt(open, open.length)!;
    expect(spot.query).toBe("ba");
    expect(insertVariable(open, spot, "base")).toEqual({ text: "u/{{base}}", cursor: 10 });
    const closed = "u/{{ba}}/x";
    expect(insertVariable(closed, variableAt(closed, 6)!, "base")).toEqual({ text: "u/{{base}}/x", cursor: 10 });
  });
  it("is not inside one before the braces, after them, or with a line in between", () => {
    expect(variableAt("{{a}} b", 7)).toBeNull();
    expect(variableAt("{{a}}", 1)).toBeNull();
    expect(variableAt("{{a\nb", 5)).toBeNull();
  });
  it("suggests those that start with the text first and the dynamic ones at the end", () => {
    const list = [variable("$guid", { dynamic: true }), variable("my_url"), variable("url")];
    expect(matchVariables(list, "u").map((v) => v.key)).toEqual(["url", "my_url", "$guid"]);
  });
  it("a saved key counts as defined only when it exists", () => {
    expect(findVariable("vault:prod", [], new Set(["prod"]))).toMatchObject({ secret: true });
    expect(findVariable("vault:other", [], new Set(["prod"]))).toBeNull();
    expect(findVariable("a", [variable("a")])?.value).toBe("v");
  });
});

describe("bulk edit", () => {
  const rows = [
    param("Accept", "*/*"),
    param("X-Off", "1", { enabled: false, description: "not now" }),
    param("Link", "https://a.dev//b", { description: "an address" }),
    param("a:b\\c", "line\nother\\n"),
    param("Odd", "left // right"),
    param("Odd2", "left // right", { description: "x // y" }),
    param("//slashes", "//"),
    param("Empty"),
  ];
  it("goes to text and back without losing anything", () => {
    expect(fromBulk(toBulk(rows), rows, () => emptyParam())).toEqual(rows);
  });
  it("without the old rows it only loses nothing that the text shows", () => {
    expect(fromBulk(toBulk(rows), [], () => emptyParam())).toEqual(rows);
  });
  it("reads what people write by hand", () => {
    expect(fromBulk("a:1\r\n\r\n//b: 2\nc\n//\n", [], () => emptyParam())).toMatchObject([{ key: "a", value: "1", enabled: true }, { key: "b", value: "2", enabled: false }, { key: "c", value: "" }]);
  });
  it("what the text does not show comes from the row with the same name", () => {
    const make = () => ({ ...emptyParam(), files: [] as string[] });
    const before = [{ ...make(), key: "f", files: ["one"] }, { ...make(), key: "f", files: ["two"] }];
    expect(fromBulk("f: \nf: \nf: ", before, make).map((r) => r.files)).toEqual([["one"], ["two"], []]);
  });
  it("takes several pasted lines as rows, but not plain text", () => {
    expect(pastedRows("a: 1\nb=2\nc\t3")).toEqual([{ key: "a", value: "1" }, { key: "b", value: "2" }, { key: "c", value: "3" }]);
    expect(pastedRows("only: one")).toBeNull();
    expect(pastedRows("some words\nwithout a mark")).toBeNull();
  });
});

describe("headers", () => {
  const request = (more: object = {}) => ({ ...newApiRequest("c"), ...more });
  const auto = (r = request(), auth = false) => automaticHeaders(r, auth).map((h) => h.key);
  it("completes values without minding the case", () => {
    expect(headerValues("content-type")).toContain("application/json");
    expect(headerValues("X-Nope")).toEqual([]);
  });
  it("adds the type of the body only when there is one", () => {
    expect(auto()).not.toContain("Content-Type");
    const r = request();
    r.body.mode = "raw";
    r.body.language = "json";
    expect(automaticHeaders(r, false).find((h) => h.key === "Content-Type")).toEqual({ key: "Content-Type", value: "application/json", replaced: false });
  });
  it("one written by hand replaces the automatic one, unless it is off", () => {
    const by = (enabled: boolean) => automaticHeaders(request({ headers: [param("user-agent", "me", { enabled })] }), false).find((h) => h.key === "User-Agent")?.replaced;
    expect(by(true)).toBe(true);
    expect(by(false)).toBe(false);
  });
  it("follows the authentication and the cookies setting", () => {
    expect(auto(request(), true)).toContain("Authorization");
    const r = request();
    r.settings.cookies = false;
    expect(auto(r)).not.toContain("Cookie");
  });
});

describe("formatting", () => {
  it("does not touch big numbers, repeated keys or variables", () => {
    expect(formatJson('{"id":12345678901234567890,"a":1,"a":2,"v":{{value}},"s":"{{x}}",{{k}}:[1.10,true,null]}')).toBe('{\n  "id": 12345678901234567890,\n  "a": 1,\n  "a": 2,\n  "v": {{value}},\n  "s": "{{x}}",\n  {{k}}: [\n    1.10,\n    true,\n    null\n  ]\n}');
  });
  it("keeps the text of the strings, with escapes and braces", () => {
    expect(formatJson('["a\\"{ , }","\\\\"]')).toBe('[\n  "a\\"{ , }",\n  "\\\\"\n]');
    expect(formatJson(' {"a":{},"b":[]} ')).toBe('{\n  "a": {},\n  "b": []\n}');
  });
  it.each(["", "{", "{a:1}", '{"a":1,}', "[1,]", '{"a" 1}', "[1 2]", '"open', "{]", "01", "{} {}", "tru", "[,1]", "1a"])("refuses what is not JSON: %s", (text) => expect(formatJson(text)).toBeNull());
  it("formatting twice changes nothing", () => {
    const once = formatJson('{"a":[{"b":1},[],{"c":[1,2]}]}')!;
    expect(formatJson(once)).toBe(once);
    expect(JSON.parse(once)).toEqual({ a: [{ b: 1 }, [], { c: [1, 2] }] });
  });
  it("indents XML and leaves the text inside tags as it is", () => {
    expect(formatXml('<?xml version="1.0"?><a><b x="1>2">t </b><c/><d><e>1</e></d></a>')).toBe('<?xml version="1.0"?>\n<a>\n  <b x="1>2">t </b>\n  <c/>\n  <d>\n    <e>1</e>\n  </d>\n</a>');
    expect(formatXml("<p>one <b>two</b> three</p>")).toBe("<p>one <b>two</b> three</p>");
  });
  it("refuses XML that does not close", () => {
    for (const text of ["<a>", "<a></b>", "text", "</a>"]) expect(formatXml(text)).toBeNull();
  });
});

describe("requests compared", () => {
  it("does not mind the order of keys nor a missing one", () => {
    expect(equal({ a: 1, b: undefined }, { a: 1 })).toBe(true);
    expect(equal([1, 2], [2, 1])).toBe(false);
    expect(equal({}, [])).toBe(false);
  });
  it("moving in the tree is not an edit", () => {
    const a = newApiRequest("c");
    expect(changedFields(a, { ...a, folderId: "f", sort: 9 })).toEqual([]);
    expect(changedFields(a, { ...a, url: "x", method: "POST" })).toEqual(["method", "url"]);
  });
  it("a typed token does not leave for the workspace nor for the conflict dialog; a variable does", () => {
    const r = newApiRequest("c");
    r.auth = { ...newApiAuth("bearer"), params: { token: newApiValue("abc123"), username: newApiValue("ana") } };
    expect(withoutTyped(r).auth.params).toMatchObject({ token: { value: "" }, username: { value: "ana" } });
    expect(r.auth.params.token.value).toBe("abc123");
    expect(fieldText(r, "auth")).not.toContain("abc123");
    r.auth.params.token = newApiValue("{{token}}");
    expect(withoutTyped(r).auth.params.token.value).toBe("{{token}}");
    expect(fieldText(r, "auth")).toContain("{{token}}");
  });
});

describe("methods and cURL", () => {
  it("accepts any token as method", () => {
    expect(["GET", "PURGE", "M-SEARCH", "x!"].every(isMethod)).toBe(true);
    expect(["", "A B", "GÉT", "A/B"].some(isMethod)).toBe(false);
  });
  it("labels fit the column", () => {
    expect([methodLabel("DELETE"), methodLabel("PROPFIND"), methodLabel(""), methodLabel("GET", "webSocket"), methodLabel("POST", "grpc")]).toEqual(["DEL", "PROPF", "GET", "WS", "gRPC"]);
  });
  it("knows a command when it sees one", () => {
    expect(["curl https://x", " $ curl -X POST x", "curl.exe x"].every(looksLikeCurl)).toBe(true);
    expect(["curl", "https://x/curl a", "curly x"].some(looksLikeCurl)).toBe(false);
  });
  it("fills the request and leaves its place, name and scripts", () => {
    const own = { ...newApiRequest("c", "f"), id: "r", name: "Mine", scripts: { preRequest: "1", test: "2" } };
    const filled = fillFrom(own, { ...newApiRequest("other"), id: "z", name: "curl", method: "PUT", url: "x" });
    expect(filled).toMatchObject({ id: "r", collectionId: "c", folderId: "f", name: "Mine", method: "PUT", url: "x", scripts: own.scripts });
  });
  it("the scheme changes the kind of request", () => {
    expect([kindOfUrl("wss://x", "http"), kindOfUrl("https://x", "webSocket"), kindOfUrl("https://x", "http"), kindOfUrl("https://x", "grpc")]).toEqual(["webSocket", "http", null, null]);
  });
});

describe("what a request inherits", () => {
  const folders = [folder("out", null, { auth: newApiAuth("basic"), settings: { ...newApiRequest("c").settings, timeoutMs: 5, cookies: false } }), folder("in", "out", { auth: newApiAuth("inherit"), settings: { ...newApiRequest("c").settings, timeoutMs: 9 } })];
  it("authentication comes from the nearest folder that has one", () => {
    expect(inheritedAuth("in", folders, newApiAuth("bearer"))).toMatchObject({ folder: "out", auth: { kind: "basic" } });
    expect(inheritedAuth(null, folders, newApiAuth("bearer"))).toMatchObject({ folder: null, auth: { kind: "bearer" } });
    expect(inheritedAuth(null, folders, newApiAuth("inherit")).auth.kind).toBe("none");
  });
  it("does not hang on folders in a circle", () => {
    expect(inheritedAuth("a", [folder("a", "b", { auth: newApiAuth("inherit") }), folder("b", "a", { auth: newApiAuth("inherit") })], newApiAuth("none")).folder).toBeNull();
  });
  it("each setting comes from the innermost level that defines it", () => {
    expect(inheritedSettings("in", folders, { ...newApiRequest("c").settings, followRedirects: false })).toEqual({ ...DEFAULT_SETTINGS, timeoutMs: 9, cookies: false, followRedirects: false });
  });
  it("shows only the fields of the choice made", () => {
    const names = (params: Record<string, string>, kind: "oauth2" | "jwt" | "oauth1") => visibleFields({ ...newApiAuth(kind), params: Object.fromEntries(Object.entries(params).map(([k, v]) => [k, newApiValue(v)])) }).map((f) => f.name);
    expect(names({ grant_type: "client_credentials" }, "oauth2")).not.toContain("authUrl");
    expect(names({}, "oauth2")).toContain("authUrl");
    expect(names({ algorithm: "ES256" }, "jwt")).toContain("privateKey");
    expect(names({ algorithm: "ES256" }, "jwt")).not.toContain("secret");
    expect(names({ signatureMethod: "RSA-SHA1" }, "oauth1")).not.toContain("consumerSecret");
  });
  it("no secret is shown as plain text", () => {
    expect(Object.values(AUTH_FIELDS).flat().filter((f) => /password|secret$|^token$|privateKey|accessToken$/i.test(f.name) && f.kind === "text")).toEqual([]);
  });
});

describe("tree", () => {
  const folders = [folder("users", null), folder("admin", "users"), folder("lost", "gone")];
  const requests = [meta("list", "users", { sort: 1 }), meta("create", "users", { method: "POST", examples: 1 }), meta("ban", "admin"), meta("ping", null)];
  const rows = (open: string[], filter = "") => treeRows(levels(folders, requests), { open: new Set(open), filter, examples: new Map([["create", [{ id: "e1", name: "ok" } as never]]]) });
  const keys = (list: ReturnType<typeof rows>) => list.map((r) => `${r.depth}${r.key}`);
  it("folders first, by order, and an orphan at the root", () => {
    expect(keys(rows(["f:users", "r:create"]))).toEqual(["0f:lost", "0f:users", "1f:admin", "1r:create", "2e:e1", "1r:list", "0r:ping"]);
    expect(rows([]).find((r) => r.key === "f:users")).toMatchObject({ open: false, count: 3 });
  });
  it("two folders one inside the other do not disappear", () => {
    const loop = levels([folder("a", "b"), folder("b", "a")], [meta("r", "a")]);
    expect(treeRows(loop, { open: new Set(["f:a", "f:b"]), filter: "", examples: new Map() })).toHaveLength(3);
  });
  it("the filter opens the way to what it finds, by name, method or address", () => {
    expect(keys(rows([], "ban"))).toEqual(["0f:users", "1f:admin", "2r:ban"]);
    expect(keys(rows([], "post"))).toEqual(["0f:users", "1r:create"]);
    expect(keys(rows([], "admin"))).toEqual(["0f:users", "1f:admin", "2r:ban"]);
    expect(rows([], "nothing")).toEqual([]);
  });
  it("a folder does not go into itself", () => {
    expect(canMoveInto(folders, [{ type: "folder", id: "users" }], "admin")).toBe(false);
    expect(canMoveInto(folders, [{ type: "folder", id: "admin" }], null)).toBe(true);
    expect(canMoveInto(folders, [{ type: "request", id: "list" }], "admin")).toBe(true);
  });
  it("drops before, after or inside, by the height of the pointer", () => {
    const list = rows(["f:users"]); // lost, users, admin, create, list, ping
    const at = (key: string) => list.findIndex((r) => r.key === key);
    const request = { type: "request", id: "ping" } as const;
    expect(dropPlace(list, at("f:users"), 0.1, request)).toEqual({ folderId: "users", before: null });
    expect(dropPlace(list, at("r:create"), 0.2, request)).toEqual({ folderId: "users", before: { type: "request", id: "create" } });
    expect(dropPlace(list, at("r:create"), 0.8, request)).toEqual({ folderId: "users", before: { type: "request", id: "list" } });
    expect(dropPlace(list, at("r:list"), 0.8, request)).toEqual({ folderId: "users", before: null });
    expect(dropPlace(list, at("f:lost"), 0.9, { type: "folder", id: "admin" })).toMatchObject({ before: { type: "folder", id: "users" } });
    expect(dropPlace(list, at("f:users"), 0.5, { type: "folder", id: "lost" })).toEqual({ folderId: "users", before: null });
    expect(dropPlace(list, 99, 0, request)).toEqual({ folderId: null, before: null });
  });
});

describe("response", () => {
  it("explains every status, known or not", () => {
    expect([statusKey(404), statusKey(418), statusKey(299), statusKey(999)]).toEqual(["s404", "c4", "c2", "c5"]);
    expect([statusTone(204), statusTone(302), statusTone(500), statusTone(0), statusTone(101)]).toEqual(["ok", "plain", "error", "error", "plain"]);
  });
  it("the bars follow each other and leave out the steps that did not happen", () => {
    const bars = timingBars({ tunnel: null, dns: 10, connect: 20, tls: null, waiting: 50, download: 20, total: 100 });
    expect(bars.map((b) => [b.step, b.from, b.size])).toEqual([["dns", 0, 0.1], ["connect", 0.1, 0.2], ["waiting", 0.3, 0.5], ["download", 0.8, 0.2]]);
    expect(timingBars({ tunnel: null, dns: 0, connect: null, tls: null, waiting: null, download: null, total: 0 })[0].size).toBe(0);
  });
  const example = (type: string, body = "{}", more: [string, string][] = []) => exampleResult({ id: "e", requestId: "r", name: "n", status: 200, statusText: "OK", headers: [param("Content-Type", type), ...more.map(([k, v]) => param(k, v))], body, language: "json" } as never).response!;
  it("picks how to show the body", () => {
    expect(bodyKind(example("application/json; charset=utf-8"))).toBe("text");
    expect(bodyKind(example("Text/HTML", "<p>"))).toBe("html");
    expect(bodyKind(example("image/png", "x"))).toBe("image");
    expect(bodyKind(example("application/pdf", "x"))).toBe("pdf");
    expect(bodyKind(example("application/json", ""))).toBe("empty");
    expect(bodyKind({ ...example("application/zip"), text: null })).toBe("binary");
  });
  it("names the file as the server says, without a path", () => {
    expect(fileName(example("application/json", "{}", [["Content-Disposition", 'attachment; filename="../a/b.json"']]), "x")).toBe("..-a-b.json");
    expect(fileName(example("application/json", "{}", [["content-disposition", "attachment; filename=a.txt; filename*=UTF-8''relat%C3%B3rio.csv"]]), "x")).toBe("relatório.csv");
    expect(fileName(example("application/json", "{}", [["content-disposition", "attachment; filename=a.txt; filename*=UTF-8''%E0%A4%A"]]), "x")).toBe("a.txt");
    expect(fileName(example("application/json"), "List: users?")).toBe("List- users-.json");
    expect(fileName(example("image/svg+xml"), "")).toBe("response.svg");
  });
});

describe("completion of pm", () => {
  const list = groupMembers([
    { path: "pm", kind: "object", doc: "" },
    { path: "pm.response", kind: "object", doc: "", stage: "test" },
    { path: "pm.request", kind: "object", doc: "" },
    { path: "pm.response.json", kind: "function", doc: "" },
  ]);
  const paths = (parent: string, stage: "test" | "preRequest") => membersAt(list, parent, stage).map((m) => m.path);
  it("offers the members of the object and only those of the stage", () => {
    expect(paths("", "test")).toEqual(["pm"]);
    expect(paths("pm", "test")).toEqual(["pm.response", "pm.request"]);
    expect(paths("pm", "preRequest")).toEqual(["pm.request"]);
    expect(paths("pm.nothing", "test")).toEqual([]);
  });
});

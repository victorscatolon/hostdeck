import { describe, expect, it } from "vitest";
import { computed, reactive } from "vue";
import type { CredentialRef } from "@/ipc/bindings/CredentialRef";
import type { FileEntry } from "@/ipc/bindings/FileEntry";
import type { Group } from "@/ipc/bindings/Group";
import { comboFromEvent, displayCombo, isValidCombo, normalizeCombo } from "@/lib/combo";
import { compareNumText } from "@/lib/decimal";
import { isMongoUri, mongoServer, splitCredentials } from "@/lib/engines";
import { toAppError } from "@/lib/errors";
import { arrange } from "@/lib/file-list";
import { score } from "@/lib/fuzzy";
import { baseName, crumbs, dirName, formatMode, isInside, joinPath } from "@/lib/paths";
import { QueryRun } from "@/lib/query-run";
import { newCredential } from "@/lib/defaults";
import { credentialValues, fillSnippet, snippetCredentials, snippetVars } from "@/lib/snippet";
import { completionSchema, defaultSchema, selectAll } from "@/lib/sql";
import { buildForest, descendants, flatten, prune } from "@/lib/tree";

describe("exact numeric order in text", () => {
  it.each([
    ["9007199254740992", "9007199254740993", -1],
    ["-9007199254740993", "-9007199254740992", -1],
    ["0.1", "0.10", 0],
    ["0.30000000000000000001", "0.3", 1],
    ["007", "7.0", 0],
    ["1e3", "999.99", 1],
    ["1.5e-7", "0.00000015", 0],
    ["-0", "0", 0],
    ["NaN", "Infinity", 1],
    ["-Infinity", "-99999999999999999999", -1],
    ["10", "9", 1],
    ["abc", "1", 1],
  ])("%s versus %s", (a, b, expected) => {
    expect(Math.sign(compareNumText(a, b))).toBe(expected);
    expect(Math.sign(compareNumText(b, a)) + 0).toBe(-expected + 0);
  });
  it("agrees with BigInt on large random values", () => {
    let seed = 7n;
    const next = () => (seed = (seed * 6364136223846793005n + 1442695040888963407n) % (1n << 90n)) - (1n << 89n);
    const values = Array.from({ length: 500 }, next);
    const sorted = values.map(String).sort(compareNumText);
    expect(sorted).toEqual([...values].sort((a, b) => (a < b ? -1 : a > b ? 1 : 0)).map(String));
  });
});

describe("snippets", () => {
  it("notices a credential chosen in a form", () => {
    const byId = new Map([["c", { ...newCredential(), id: "c", secretId: "s" }]]);
    const form = reactive<{ body: string; credentials: Record<string, CredentialRef> }>({ body: "{{a}}", credentials: {} });
    const bound = computed(() => snippetCredentials(form, byId));
    expect(bound.value).toEqual({});
    form.credentials.a = { credentialId: "c", fieldId: null };
    expect(Object.keys(bound.value)).toEqual(["a"]);
  });
  it("fills variables with credentials that still exist", () => {
    const c = { ...newCredential(), id: "c", name: "GitHub", secretId: "s1", totpSecretId: "s3", fields: [{ id: "f", label: "Recovery", secretId: "s2" }, { id: "g", label: "Empty", secretId: null }] };
    const ref = (credentialId: string, fieldId: string | null = null) => ({ credentialId, fieldId });
    const credentials = { a: ref("c"), b: ref("c", "f"), gone: ref("x"), empty: ref("c", "g"), unused: ref("c") };
    expect(snippetCredentials({ body: "{{a}} {{b}} {{gone}} {{empty}} {{toString}}", credentials }, new Map([["c", c]]))).toEqual({ a: ref("c"), b: ref("c", "f") });
    expect(credentialValues([c]).map((v) => [v.label, v.secretId])).toEqual([["GitHub", "s1"], ["GitHub: Recovery", "s2"]]);
  });
  it("lists variables once, with the first default", () => {
    expect(snippetVars("x {{a}} {{b:1 2}} {{a:z}} {{ação}}")).toEqual([
      { name: "a", initial: "z" },
      { name: "b", initial: "1 2" },
      { name: "ação", initial: "" },
    ]);
  });
  it("replaces literally, interpreting neither $& nor variables in the value", () => {
    expect(fillSnippet("echo {{a}} {{b}}", { a: "$&", b: "{{a}}" })).toBe("echo $& {{a}}");
    expect(fillSnippet("{{constructor}}", {})).toBe("{{constructor}}");
  });
});

describe("paths", () => {
  it("POSIX and Windows", () => {
    expect(joinPath("/", "a")).toBe("/a");
    expect(joinPath("C:\\", "a")).toBe("C:\\a");
    expect(joinPath("C:\\a", "b")).toBe("C:\\a\\b");
    expect([dirName("/a/b"), dirName("/a"), dirName("C:\\a"), dirName("C:\\a\\b")]).toEqual(["/a", "/", "C:\\", "C:\\a"]);
    // Backslash is a valid character in a POSIX file name.
    expect(baseName("/tmp/a\\b")).toBe("a\\b");
    expect(crumbs("C:\\x\\y").map((c) => c.path)).toEqual(["/", "C:\\", "C:\\x", "C:\\x\\y"]);
  });
  it("detects a folder inside itself without confusing prefixes", () => {
    expect([isInside("/a", "/a/b"), isInside("/a", "/a"), isInside("/a", "/ab")]).toEqual([true, true, false]);
  });
  it("shows special bits", () => {
    expect([formatMode(0o755), formatMode(0o4755), formatMode(0o1777), formatMode(0o2644)]).toEqual(["rwxr-xr-x", "rwsr-xr-x", "rwxrwxrwt", "rw-r-Sr--"]);
  });
  it("sorts folders first and numbers naturally", () => {
    const e = (name: string, patch: Partial<FileEntry> = {}): FileEntry => ({ name, path: name, kind: "file", targetIsDir: false, size: 0, modified: 0, mode: 0, owner: null, group: null, hidden: name.startsWith("."), ...patch });
    const list = [e("a10"), e("a2"), e(".x"), e("z", { kind: "dir" }), e("l", { kind: "symlink", targetIsDir: true })];
    const names = (desc: boolean, hidden = false) => arrange(list, { sort: "name", desc, hidden, filter: "" }).map((x) => x.name);
    expect(names(false)).toEqual(["l", "z", "a2", "a10"]);
    expect(names(true)).toEqual(["z", "l", "a10", "a2"]);
    expect(names(false, true)).toContain(".x");
  });
});

describe("groups", () => {
  const g = (id: string, parentId: string | null): Group => ({ id, name: id, scope: "host", parentId, color: null, sort: 0 });
  it("a cycle created by the sync hides nothing", () => {
    const forest = buildForest([g("a", "b"), g("b", "a"), g("c", "c"), g("d", "b")], [{ groupId: "a" }, { groupId: "gone" }]);
    expect(flatten(forest.roots).map((n) => n.group.id).sort()).toEqual(["a", "b", "c", "d"]);
    expect(forest.loose).toHaveLength(1);
  });
  it("prunes empty branches and lists descendants even with a cycle", () => {
    const groups = [g("a", null), g("b", "a"), g("c", null)];
    expect(flatten(prune(buildForest(groups, [{ groupId: "b" }]).roots)).map((n) => n.group.id)).toEqual(["a", "b"]);
    expect([...descendants([g("a", "b"), g("b", "a")], "a")].sort()).toEqual(["a", "b"]);
  });
});

describe("shortcuts and search", () => {
  const key = (k: string, code: string, mods: Partial<KeyboardEvent> = {}) => ({ key: k, code, ctrlKey: false, metaKey: false, altKey: false, shiftKey: false, ...mods });
  it("Mod is Ctrl outside macOS and Cmd on it", () => {
    expect(comboFromEvent(key("k", "KeyK", { ctrlKey: true }), false)).toBe("Mod+K");
    expect(comboFromEvent(key("k", "KeyK", { ctrlKey: true }), true)).toBe("Ctrl+K");
    expect(comboFromEvent(key("k", "KeyK", { metaKey: true }), true)).toBe("Mod+K");
    expect(comboFromEvent(key("!", "Digit1", { ctrlKey: true, shiftKey: true }), false)).toBe("Mod+Shift+1");
    expect(comboFromEvent(key("Shift", "ShiftLeft", { shiftKey: true }), false)).toBeNull();
  });
  it("normalises the order and refuses keys without a modifier", () => {
    expect(normalizeCombo("shift + Mod+Shift+p")).toBe("Mod+Shift+P");
    expect([isValidCombo("K"), isValidCombo("Shift+K"), isValidCombo("Mod+K"), isValidCombo("F5")]).toEqual([false, false, true, true]);
    expect(displayCombo("Mod+Shift+K", true)).toBe("⌘⇧K");
  });
  it("search ignores accents, requires all terms and prefers word starts", () => {
    expect(score("producao", "Produção web")).toBeGreaterThan(0);
    expect(score("web prod", "Produção web")).toBeGreaterThan(0);
    expect(score("web db", "Produção web")).toBe(0);
    expect(score("web", "shop web")).toBeGreaterThan(score("web", "cobweb"));
  });
});

describe("query result", () => {
  it("separates statements, pauses at the page and ends", () => {
    const run = new QueryRun();
    run.handle({ type: "statement", index: 0, sql: "a" });
    run.handle({ type: "statementDone", index: 0, rowsAffected: 2, rowsReturned: 0, elapsedMs: 1 });
    run.handle({ type: "statement", index: 1, sql: "b" });
    run.handle({ type: "columns", index: 1, columns: [], editable: null });
    run.handle({ type: "rows", index: 1, rows: [["1"], ["2"]] });
    run.handle({ type: "pageEnd", index: 1 });
    expect([run.state.pausedAt, run.state.results[1].hasMore, run.state.results[1].count]).toEqual([1, true, 2]);
    run.handle({ type: "finished" });
    expect([run.state.running, run.state.pausedAt, run.state.results[1].hasMore]).toEqual([false, null, false]);
  });
  it("a failure before any event becomes a result with an error", () => {
    const run = new QueryRun();
    run.fail({ code: "network", message: "x", detail: null }, "select 1");
    expect([run.state.running, run.state.results[0].error?.code, run.state.results[0].sql]).toEqual([false, "network", "select 1"]);
  });
});

it("SQL names are quoted according to the database", () => {
  expect(selectAll({ schema: 'a"b', name: "t" }, "postgres")).toBe('SELECT * FROM "a""b"."t";');
  expect(selectAll({ schema: null, name: "a`b" }, "mysql")).toBe("SELECT * FROM `a``b`;");
  expect(selectAll({ schema: "dbo", name: "a]b" }, "sqlserver")).toBe("SELECT * FROM [dbo].[a]]b];");
  expect(selectAll({ schema: "APP", name: 'a"b' }, "oracle")).toBe('SELECT * FROM "APP"."a""b";');
  expect(selectAll({ schema: null, name: "a\\`b" }, "clickhouse")).toBe("SELECT * FROM `a\\\\``b`;");
  expect(selectAll({ schema: "shop", name: 'a"b' }, "mongodb")).toBe('db.getSiblingDB("shop").getCollection("a\\"b").find({})');
  expect(completionSchema([{ schema: "s", name: "t", columns: ["x"] }, { schema: null, name: "__proto__", columns: [] }])).toMatchObject({ s: { t: ["x"] } });
});

it("each Redis type is read with its command", () => {
  const read = (name: string, type: string | null, schema: string | null = null) => selectAll({ schema, name }, "redis", type);
  expect(read("cart:1", "hash")).toBe('HGETALL "cart:1"');
  expect(read("k", "list", "db3")).toBe('SELECT 3\nLRANGE "k" 0 999');
  expect(read('a "b"\n\u0001', "string")).toBe('GET "a \\"b\\"\\n\\x01"');
  expect(read("k", "unknown")).toBe('TYPE "k"');
});

it("the default schema depends on the database", () => {
  const of = (driver: "postgres" | "sqlserver" | "oracle" | "clickhouse" | "mysql", database: string | null = null) => defaultSchema({ driver, database, username: "app" });
  expect([of("postgres", "shop"), of("sqlserver", "shop"), of("oracle", "XE"), of("clickhouse"), of("mysql", "shop"), of("mysql")]).toEqual(["public", "dbo", "APP", "default", "shop", null]);
});

it("the password leaves the MongoDB address", () => {
  expect(splitCredentials("mongodb+srv://ana:p%40ss:1@cluster.example.net/shop?x=1")).toEqual({ address: "mongodb+srv://cluster.example.net/shop?x=1", username: "ana", password: "p@ss:1" });
  expect(splitCredentials("mongodb://h/a@b")).toBeNull();
  expect(splitCredentials("db.example.com")).toBeNull();
  // The place Atlas leaves for the password is not one.
  expect(splitCredentials("mongodb+srv://ana:<db_password>@c.example.net/")).toMatchObject({ username: "ana", password: "" });
});

it("recognises a MongoDB connection string and what fits in the other fields", () => {
  for (const uri of ["mongodb://h", "mongodb://a:1,b:2/shop?replicaSet=rs", "mongodb+srv://c.example.net/?retryWrites=true"]) expect(isMongoUri(uri), uri).toBe(true);
  for (const uri of ["", "h:27017", "mongodb://", "mongodb:///shop", "postgres://h", "mongodb://h/a b"]) expect(isMongoUri(uri), uri).toBe(false);
  expect(mongoServer("mongodb://db.local:27018/shop?tls=true")).toEqual({ address: "db.local", port: 27018, database: "shop" });
  expect(mongoServer("mongodb://[::1]")).toEqual({ address: "::1", port: 27017, database: "" });
  for (const uri of ["mongodb+srv://c.example.net", "mongodb://a,b/shop"]) expect(mongoServer(uri), uri).toBeNull();
});

it("any rejection becomes an AppError", () => {
  expect(toAppError({ code: "timeout", message: "m" })).toEqual({ code: "timeout", message: "m", detail: null });
  expect(toAppError({ code: "ENOENT" }).code).toBe("internal");
  expect(toAppError(new Error("x"))).toMatchObject({ code: "internal", message: "x" });
});

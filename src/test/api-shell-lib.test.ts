import { describe, expect, it } from "vitest";
import type { ApiConversionNote } from "@/ipc/bindings/ApiConversionNote";
import type { ApiRunStep } from "@/ipc/bindings/ApiRunStep";
import type { ApiTest } from "@/ipc/bindings/ApiTest";
import { newApiFolder, newApiRequest, newApiValue, newApiVariable } from "@/lib/api/collections/defaults";
import { fileName, sourceOf } from "@/lib/api/collections/formats";
import { parseHttpBlock } from "@/lib/api/collections/http-block";
import { groupNotes } from "@/lib/api/collections/notes";
import { chosenItems, mergeRows, moveRow, runRows, stepState, totalsOf } from "@/lib/api/collections/run";
import { localChanges, repeatedNames, tidyVariables, variablesFromText, variablesToText } from "@/lib/api/collections/variables";

const stored = { value: "", secretId: "s1", credential: null };
const secret = (key: string) => ({ ...newApiVariable(key), secret: true, value: stored });

describe("variables", () => {
  it("never writes a secret in the text, and keeps it when the text comes back", () => {
    const list = [newApiVariable("base", "https://a.example"), secret("token")];
    const text = variablesToText(list);
    expect(text).toContain("https://a.example");
    expect(text).not.toContain("s1");
    const back = variablesFromText(text, list);
    expect(back.find((v) => v.key === "token")).toMatchObject({ secret: true, value: stored });
    expect(back.find((v) => v.key === "base")!.value.value).toBe("https://a.example");
  });
  it("replaces the secret typed in the text and drops the lines removed", () => {
    const back = variablesFromText("token: new", [secret("token"), newApiVariable("gone", "1")]);
    expect(back).toHaveLength(1);
    expect(back[0]).toMatchObject({ key: "token", secret: true, value: { value: "new", secretId: null } });
  });
  it("finds repeated names among those that are on", () => {
    expect([...repeatedNames([newApiVariable("a"), newApiVariable(" a "), newApiVariable("b"), { ...newApiVariable("b"), enabled: false }, newApiVariable(), newApiVariable()])]).toEqual(["a"]);
  });
  it("tidies names", () => expect(tidyVariables([newApiVariable(" a "), newApiVariable("  ")]).map((v) => v.key)).toEqual(["a"]));
  it("clears the values of this computer of what was renamed or removed", () => {
    const changes = localChanges({ old: newApiValue("1"), same: newApiValue("2"), off: newApiValue("3") }, { fresh: newApiValue("1"), same: newApiValue("2") }, [newApiVariable("fresh"), newApiVariable("same"), secret("off")]);
    expect(changes).toEqual([
      { key: "old", value: null, secret: false },
      { key: "off", value: null, secret: true },
      { key: "fresh", value: newApiValue("1"), secret: false },
    ]);
  });
});

describe("runner", () => {
  const folder = (id: string, parentId: string | null, sort: number) => ({ ...newApiFolder("c", parentId), id, name: id.toUpperCase(), sort });
  const request = (id: string, folderId: string | null, sort = 0, kind: "http" | "webSocket" = "http") => {
    const r = newApiRequest("c", folderId);
    return { id, collectionId: "c", folderId, name: id, sort, kind, method: r.method, url: "", examples: 0, draft: false } as Parameters<typeof runRows>[0]["requests"][number];
  };
  const tree = { folders: [folder("f", null, 0), folder("g", "f", 0)], requests: [request("top", null), request("one", "f", 1), request("two", "f", 2), request("deep", "g"), request("ws", null, 9, "webSocket")] };
  it("follows the tree, without conversations", () => {
    const rows = runRows(tree, []);
    expect(rows.map((r) => r.id)).toEqual(["deep", "one", "two", "top"]);
    expect(rows.every((r) => r.on)).toBe(true);
    expect(rows[0].folder).toBe("F / G");
  });
  it("turns on what is inside a chosen folder", () => expect(runRows(tree, [{ id: "f", folder: true }]).filter((r) => r.on).map((r) => r.id)).toEqual(["deep", "one", "two"]));
  it("brings back the choice and its order", () => {
    const natural = runRows(tree, []);
    expect(chosenItems(natural, natural)).toEqual([]);
    const moved = moveRow(natural, 3, 0).map((r) => ({ ...r, on: r.id !== "one" }));
    const again = runRows(tree, chosenItems(moved, natural));
    expect(again.map((r) => [r.id, r.on])).toEqual([["top", true], ["deep", true], ["two", true], ["one", false]]);
  });
  it("keeps the order after the tree changes, with the new ones off", () => {
    const before = moveRow(runRows(tree, []), 3, 0);
    const now = runRows({ ...tree, requests: [...tree.requests.filter((r) => r.id !== "one"), request("new", null, 5)] }, []);
    expect(mergeRows(before, now).map((r) => [r.id, r.on])).toEqual([["top", true], ["deep", true], ["two", true], ["new", false]]);
  });
  it("ignores moves out of the list", () => expect(moveRow(runRows(tree, []), 0, 9).map((r) => r.id)).toEqual(["deep", "one", "two", "top"]));

  const step = (tests: ApiTest["status"][], more: Partial<ApiRunStep["result"]> = {}) =>
    ({ result: { tests: tests.map((status) => ({ name: "", status, message: null })), failure: null, scriptErrors: [], skipped: false, ...more } }) as unknown as ApiRunStep;
  it("tells the state of each response", () => {
    const failure = { phase: "connect", error: null, certificate: null, address: null } as const;
    expect([step(["passed"]), step(["passed", "failed"]), step([]), step(["skipped"]), step([], { skipped: true }), step(["passed"], { failure })].map(stepState)).toEqual(["passed", "failed", "plain", "plain", "skipped", "error"]);
    expect(totalsOf([step(["passed", "failed", "skipped"]), step([], { failure })])).toEqual({ requests: 2, passed: 1, failed: 1, errors: 1 });
  });
});

describe("notes of a conversion", () => {
  const note = (code: ApiConversionNote["code"], level: ApiConversionNote["level"], place = ""): ApiConversionNote => ({ code, level, place, detail: "" });
  it("joins by reason, with what was left out first", () => {
    const groups = groupNotes([note("localFile", "info", "a"), note("localFile", "lossy", "b"), note("externalRef", "info"), note("unsupportedAuth", "skipped")]);
    expect(groups.map((g) => [g.code, g.level, g.items.length])).toEqual([["unsupportedAuth", "skipped", 1], ["localFile", "lossy", 2], ["externalRef", "info", 1]]);
  });
});

describe("formats", () => {
  it("tells an address from content", () => {
    expect(sourceOf("  ")).toBeNull();
    expect(sourceOf(" https://a.example/openapi.json \n")).toEqual({ type: "url", value: "https://a.example/openapi.json" });
    expect(sourceOf("curl https://a.example")?.type).toBe("text");
    expect(sourceOf("https://a.example\nhttps://b.example")?.type).toBe("text");
    expect(sourceOf("file:///etc/passwd")?.type).toBe("text");
  });
  it("makes names every system accepts", () => {
    expect(fileName('a/b\\c:"d"')).toBe("a_b_c__d_");
    expect(fileName("..")).toBe("api");
    expect(fileName("../../x")).not.toMatch(/[\\/]|^\./);
  });
});

describe("http blocks of the notes", () => {
  it("reads method, address, headers and body", () => {
    const r = parseHttpBlock('### New order\n@base = x\nPOST https://a.example/orders?draft=1 HTTP/1.1\r\nContent-Type: application/json\n# a comment\nX-Id: 7\n\n{"a": 1}\n\n###\nGET https://b.example')!;
    expect(r).toMatchObject({ name: "New order", method: "POST", body: { mode: "raw", language: "json", raw: '{"a": 1}' } });
    expect(r.headers!.map((h) => [h.key, h.value])).toEqual([["Content-Type", "application/json"], ["X-Id", "7"]]);
    expect(r.query!.map((q) => [q.key, q.value])).toEqual([["draft", "1"]]);
  });
  it("accepts an address alone, one split in lines and one with variables", () => {
    expect(parseHttpBlock("https://a.example")).toMatchObject({ method: "GET", url: "https://a.example" });
    expect(parseHttpBlock("GET https://a.example/x\n  ?a=1\n  &b=2")!.query).toHaveLength(2);
    expect(parseHttpBlock("GET {{ base }}/orders")!.url).toContain("base");
  });
  it("uses the Host header with a path alone", () => {
    const r = parseHttpBlock("GET /orders HTTP/1.1\nHost: a.example\n")!;
    expect(r.url).toBe("https://a.example/orders");
    expect(r.headers).toEqual([]);
    expect(parseHttpBlock("GET /orders")).toBeNull();
  });
  it.each(["", "\n\n", "# only a comment", "This is a sentence.", "HTTP/1.1 200 OK"])("refuses %j", (code) => expect(parseHttpBlock(code)).toBeNull());
});

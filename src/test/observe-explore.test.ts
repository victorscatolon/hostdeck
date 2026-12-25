import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { createPinia, setActivePinia } from "pinia";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { effectScope, nextTick, ref } from "vue";
import type { FoundResource } from "@/ipc/bindings/FoundResource";
import type { LogLine } from "@/ipc/bindings/LogLine";
import type { SearchResult } from "@/ipc/bindings/SearchResult";
import type { ServiceLink } from "@/ipc/bindings/ServiceLink";
import type { Span } from "@/ipc/bindings/Span";
import { environmentOf, findLink, isExact, logKeys, missingIn, spanPlace, spanTime, spanTree, toDraft, toQuery, traceBounds, visibleSpans, webUrl, widgetKinds } from "@/lib/observe/explore";
import { linkService } from "@/lib/observe/explore-links";
import { useOperation } from "@/lib/observe/explore-query";
import { newQuery, parseObserveQuery } from "@/lib/observe/parse";
import { foundKey, mergeFound, useSourceSearch } from "@/lib/observe/search";
import { measures, SUMMARY_INTERVAL, useHostSummary } from "@/lib/observe/summary";
import { parseLayout, toJson } from "@/lib/workspace";
import { useEntities } from "@/stores/entities";

let calls: [string, Record<string, unknown>][] = [];
let handlers: Record<string, (a: Record<string, unknown>) => unknown> = {};
const sent = (cmd: string) => calls.filter(([c]) => c === cmd).map(([, a]) => a);
beforeEach(() => {
  setActivePinia(createPinia());
  calls = [];
  handlers = {};
  mockIPC((cmd, args) => {
    calls.push([cmd, args as Record<string, unknown>]);
    return handlers[cmd]?.(args as Record<string, unknown>);
  });
});
afterEach(() => {
  clearMocks();
  vi.useRealTimers();
});

const span = (id: string, parentId: string | null, startMs: number, durationMs = 10, error = false): Span => ({ id, parentId, name: id, service: "s", startMs, durationMs, error, attributes: {} });
const names = (spans: Span[], collapsed = new Set<number>()) => visibleSpans(spanTree(spans), collapsed).map((n) => `${"-".repeat(n.depth)}${n.span.id}`);

describe("trace", () => {
  it("is a tree by parent, ordered by start", () => {
    expect(names([span("c", "a", 5), span("a", null, 0), span("b", "a", 2), span("d", "b", 3)])).toEqual(["a", "-b", "--d", "-c"]);
  });
  it("keeps spans without a known parent, marked", () => {
    const roots = spanTree([span("a", null, 0), span("x", "lost", 4), span("y", "x", 5)]);
    expect(roots.map((r) => [r.span.id, r.orphan, r.children.length])).toEqual([["a", false, 0], ["x", true, 1]]);
  });
  it("loses nothing with cycles, a span that is its own parent or repeated ids", () => {
    expect(names([span("a", "b", 0), span("b", "a", 1)])).toEqual(["a", "-b"]);
    expect(names([span("a", "a", 0)])).toEqual(["a"]);
    expect(names([span("a", null, 0), span("a", null, 1), span("b", "a", 2)])).toEqual(["a", "-b", "a"]);
  });
  it("collapses a branch and counts the errors in it", () => {
    const spans = [span("a", null, 0), span("b", "a", 1), span("c", "b", 2, 1, true), span("d", "b", 3, 1, true)];
    expect(names(spans, new Set([1]))).toEqual(["a", "-b"]);
    expect(spanTree(spans)[0].errorsBelow).toBe(2);
  });
  it("handles a very deep trace", () => {
    const deep = Array.from({ length: 20_000 }, (_, i) => span(`s${i}`, i ? `s${i - 1}` : null, i));
    expect(visibleSpans(spanTree(deep), new Set())).toHaveLength(20_000);
  });
  it("places the bars inside the whole trace", () => {
    const bounds = traceBounds([span("a", null, 100, 200), span("b", "a", 50, 10)]);
    expect(bounds).toEqual({ start: 50, duration: 250 });
    expect(spanPlace(span("a", null, 100, 200), bounds)).toEqual({ left: 0.2, width: 0.8 });
    expect(spanPlace(span("x", null, 50, 0), { start: 50, duration: 0 })).toEqual({ left: 0, width: 1 });
    expect(traceBounds([])).toEqual({ start: 0, duration: 0 });
  });
  it("writes durations from microseconds to minutes", () => {
    expect([0, 0.38, 3.42, 1700.2, 999.7, 65_000].map(spanTime)).toEqual(["0 ms", "380 µs", "3.42 ms", "1.7 s", "1 s", "1 min 5 s"]);
  });
});

describe("queries", () => {
  it("an expression replaces the filters only while it is in use", () => {
    const draft = toDraft({ ...newQuery("logs"), filters: { service: " api ", environment: "", text: "boom", onlyErrors: true, traceId: "" } });
    expect(toQuery(draft).filters).toMatchObject({ service: "api", text: "boom", onlyErrors: true });
    draft.expression = "SELECT 1";
    expect(toQuery(draft).expression).toBe("");
    draft.advanced = true;
    expect(toQuery(draft)).toEqual({ ...newQuery("logs"), expression: "SELECT 1" });
  });
  it("says what is missing before asking", () => {
    expect(missingIn(newQuery("metrics"), false)).toBe("expression");
    expect(missingIn({ ...newQuery("metrics"), preset: "cpu" }, false)).toBeNull();
    expect(missingIn(newQuery("logs"), true)).toBe("dataSource");
    expect(missingIn(newQuery("alerts"), true)).toBeNull();
  });
  it("survives being saved in a workspace", () => {
    const query = { ...newQuery("errors"), filters: { ...newQuery().filters, service: "api" } };
    const pane = { kind: "explore" as const, source: { type: "source" as const, sourceId: "x" }, query, minutes: 180 };
    const back = parseLayout(toJson({ version: 1, active: 0, tabs: [{ root: { type: "leaf", id: "l", pane } }] }));
    expect(back?.tabs[0].root).toMatchObject({ pane });
    expect(parseObserveQuery("no")).toBeUndefined();
  });
  it("offers only the widgets that can draw the answer", () => {
    expect(widgetKinds("logs", "logs")).toEqual(["logs"]);
    expect(widgetKinds("logs", "table")).toContain("table");
    expect(widgetKinds("metrics", null)).toEqual(["series", "number", "table"]);
  });
  it("only opens web pages", () => {
    expect(webUrl("https://a.example/x")).toBe("https://a.example/x");
    for (const bad of ["javascript:alert(1)", "file:///etc/passwd", "a.example", "", null, "data:text/html,x"]) expect(webUrl(bad)).toBeNull();
  });
  it("recognises the usual names of the environments", () => {
    expect(["Production", "prod", "stg", "development", "eu-west", ""].map(environmentOf)).toEqual(["production", "production", "staging", "dev", "none", "none"]);
  });
});

describe("logs of a trace", () => {
  const line = (more: Partial<LogLine>): LogLine => ({ atMs: 1, level: null, message: "m", service: null, traceId: null, attributes: {}, ...more });
  it("is exact only when every line carries the id", () => {
    expect(isExact([line({ traceId: "ABC" }), line({ message: "trace=abc x" }), line({ attributes: { "trace.id": "abc" } })], "abc")).toBe(true);
    expect(isExact([line({ traceId: "abc" }), line({})], "abc")).toBe(false);
    expect(isExact([], "abc")).toBe(false);
  });
  it("repeated lines have different keys", () => expect(new Set(logKeys([line({}), line({}), line({ atMs: 2 })])).size).toBe(3));
});

const link = (more: Partial<ServiceLink>): ServiceLink => ({ id: "l", name: "api", sourceId: "s1", service: "id-1", environment: "", hostId: null, favorite: false, ...more });
describe("applications", () => {
  const source = { type: "source" as const, sourceId: "s1" };
  it("are found by id or name, in the same source and environment", () => {
    const links = [link({ id: "prod", environment: "production" }), link({ id: "stg", environment: "staging" }), link({ id: "other", sourceId: "s2" })];
    expect(findLink(links, source, "id-1", "staging")?.id).toBe("stg");
    expect(findLink(links, source, "api")?.id).toBe("prod");
    expect(findLink(links, source, "id-1", "dev")).toBeNull();
    expect(findLink(links, { type: "host", hostId: "s1" }, "id-1")).toBeNull();
  });
  it("the record goes away with the last thing it remembers", async () => {
    handlers.entity_save = (a) => ({ ...(a.value as object), id: "new" });
    await linkService("s1", "api", "", { favorite: true });
    await linkService("s1", "api", "", { hostId: "h" });
    expect(useEntities().lists.serviceLink).toMatchObject([{ id: "new", favorite: true, hostId: "h" }]);
    await linkService("s1", "api", "", { favorite: false });
    expect(sent("entity_delete")).toHaveLength(0);
    await linkService("s1", "api", "", { hostId: null });
    expect(useEntities().lists.serviceLink).toEqual([]);
  });
});

const found = (sourceId: string, name: string, more: Partial<FoundResource["resource"]> = {}): FoundResource => ({ source: { type: "source", sourceId }, sourceName: sourceId, sourceKind: "signoz", resource: { id: name, name, kind: "application", detail: "", environment: "", url: null, ...more } });
describe("search", () => {
  it("the same name in two sources stays as two; a repetition does not", () => {
    const out = mergeFound([found("b", "api"), found("a", "api"), found("a", "api"), found("a", "api", { environment: "staging" })], "api", []);
    expect(out.map(foundKey)).toHaveLength(3);
  });
  it("puts the closest name first and leaves out favourites and dashboards without an address", () => {
    const list = [found("a", "old-middleware"), found("a", "middleware"), found("a", "middle", { kind: "dashboard" }), found("a", "middle-dash", { kind: "dashboard", url: "https://g.example/d" }), found("s1", "middle-fav")];
    const out = mergeFound(list, "middleware", [link({ service: "middle-fav" })]).map((r) => r.resource.name);
    expect(out[0]).toBe("middleware");
    expect(out).not.toContain("middle");
    expect(out).toContain("middle-dash");
    expect(out).not.toContain("middle-fav");
  });
  it("waits for a pause, cancels the previous search and ignores its answer", async () => {
    vi.useFakeTimers();
    const answers: ((r: SearchResult) => void)[] = [];
    handlers.observe_search = () => new Promise<SearchResult>((resolve) => answers.push(resolve));
    const text = ref("");
    const scope = effectScope();
    const search = scope.run(() => useSourceSearch(() => text.value, () => true))!;
    text.value = "a";
    await vi.advanceTimersByTimeAsync(1000);
    expect(sent("observe_search")).toHaveLength(0);
    text.value = "ap";
    await vi.advanceTimersByTimeAsync(100);
    text.value = "api";
    await vi.advanceTimersByTimeAsync(299);
    expect(sent("observe_search")).toHaveLength(0);
    await vi.advanceTimersByTimeAsync(1);
    expect(sent("observe_search")).toMatchObject([{ text: "api" }]);
    text.value = "apix";
    await vi.advanceTimersByTimeAsync(300);
    expect(sent("op_cancel")).toEqual([{ opId: sent("observe_search")[0].opId }]);
    answers[0]({ found: [found("a", "api")], failures: [] });
    await vi.advanceTimersByTimeAsync(0);
    expect(search.result.value).toBeNull();
    answers[1]({ found: [], failures: [] });
    await vi.advanceTimersByTimeAsync(0);
    expect(search.result.value).toEqual({ found: [], failures: [] });
    expect(search.searching.value).toBe(false);
    scope.stop();
  });
});

describe("one query at a time", () => {
  it("the late answer of a replaced query is ignored, and cancelling keeps the data", async () => {
    const scope = effectScope();
    const op = scope.run(() => useOperation<string>())!;
    let first!: (v: string) => void;
    const slow = op.run(() => new Promise<string>((r) => (first = r)));
    expect(await op.run(() => Promise.resolve("second"))).toBe(true);
    first("first");
    expect(await slow).toBe(false);
    expect(op.data.value).toBe("second");
    expect(sent("op_cancel")).toHaveLength(1);
    void op.run(() => new Promise(() => undefined));
    op.cancel();
    expect([op.busy.value, op.data.value, op.error.value]).toEqual([false, "second", null]);
    await op.run(() => Promise.reject(new Error("no")));
    expect(op.error.value?.message).toBe("no");
    scope.stop();
  });
});

describe("summary on the deck", () => {
  it("asks only while shown and connected, and a failure hides it", async () => {
    vi.useFakeTimers();
    let fails = false;
    handlers.observe_host_summary = () => {
      if (fails) throw new Error("no");
      return { cpu: 10.4, memory: null, disk: 140 };
    };
    const connected = ref(true);
    const shown = ref(true);
    const scope = effectScope();
    const summary = scope.run(() => useHostSummary(() => "h", () => connected.value, () => shown.value))!;
    const asked = () => sent("observe_host_summary").length;
    await vi.advanceTimersByTimeAsync(0);
    expect(measures(summary.value)).toEqual([{ key: "cpu", value: 10 }, { key: "disk", value: 100 }]);
    shown.value = false;
    await nextTick();
    await vi.advanceTimersByTimeAsync(SUMMARY_INTERVAL * 3);
    expect(asked()).toBe(1);
    expect(summary.value).not.toBeNull();
    shown.value = true;
    await nextTick();
    await vi.advanceTimersByTimeAsync(0);
    expect(asked()).toBe(2);
    fails = true;
    await vi.advanceTimersByTimeAsync(SUMMARY_INTERVAL);
    expect([asked(), summary.value]).toEqual([3, null]);
    connected.value = false;
    await nextTick();
    await vi.advanceTimersByTimeAsync(SUMMARY_INTERVAL * 2);
    expect(asked()).toBe(3);
    scope.stop();
  });
});

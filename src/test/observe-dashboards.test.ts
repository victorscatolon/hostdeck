import { createPinia, setActivePinia } from "pinia";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { effectScope, nextTick, ref } from "vue";
import type { QueryRequest } from "@/ipc/bindings/QueryRequest";
import type { QueryResult } from "@/ipc/bindings/QueryResult";
import type { Series } from "@/ipc/bindings/Series";
import { alignSeries, assignSlots, displayNames, MAX_DRAWN, pickSeries, summarize, valueRange } from "@/lib/observe/chart";
import { formatValue } from "@/lib/observe/format";
import { untilNext, useRefreshClock, useWidgetQuery } from "@/lib/observe/refresh";
import { newSource, sendsInClear, tidySource, urlProblem } from "@/lib/observe/source-kinds";
import { databasePlan, hostPlan, servicePlan } from "@/lib/observe/templates";
import { dialectOf, expandExpression, expandQuery, VariableError } from "@/lib/observe/variables";
import { newQuery } from "@/lib/observe/parse";
import { arrange, collides, freePlace, kindsFor, movedItems, narrow, parseMoment, placeItem, tableToSeries, toFigures, type Placed } from "@/lib/observe/widgets";

const ipc = vi.hoisted(() => ({ observeQuery: vi.fn(), opCancel: vi.fn(() => Promise.resolve()) }));
vi.mock("@/ipc/commands", async (original) => ({ ...(await original<object>()), ...ipc }));
beforeEach(() => {
  setActivePinia(createPinia());
  vi.clearAllMocks();
});

const series = (name: string, points: Series["points"], labels = {}): Series => ({ name, labels, unit: "none", points });

describe("variables", () => {
  const all = (value: string) => [{ name: "service", value, choices: [] }];
  const sql = dialectOf("SQL", "postgres");
  const mysql = dialectOf("SQL", "mysql");
  const prom = dialectOf("PromQL");
  it("escapes inside quotes as the language does", () => {
    expect(() => expandExpression("filter app = '$service'", all("o'x"), dialectOf("CloudWatch"))).toThrow(VariableError);
    expect(expandExpression("name = '$service'", all("it's"), sql)).toBe("name = 'it''s'");
    expect(expandExpression("name = '$service'", all("\\' OR 1=1 -- "), mysql)).toBe("name = '\\\\'' OR 1=1 -- '");
    expect(expandExpression("name = E'it''s $service'", all("\\'"), sql)).toBe("name = E'it''s \\\\'''");
    expect(expandExpression('up{job="$service"}', all('a"b\\c'), prom)).toBe('up{job="a\\"b\\\\c"}');
    expect(expandExpression("appName = '$service'", all("o'x"), dialectOf("NRQL"))).toBe("appName = 'o\\'x'");
  });
  it("refuses what would leave its place", () => {
    const fails = (text: string, value: string, dialect = sql) => {
      try {
        expandExpression(text, all(value), dialect);
      } catch (e) {
        return (e as VariableError).problem.reason;
      }
      return "accepted";
    };
    expect(fails("SELECT * FROM $service", "a; DROP TABLE b")).toBe("notWord");
    expect(fails("SELECT $service", "1--2")).toBe("notWord");
    expect(fails("rate(x[$service])", "", prom)).toBe("empty");
    expect(fails("up{job=~`$service`}", "a`b", prom)).toBe("quote");
    // Behind Grafana the language is only known by the data source.
    expect(fails("x = '$service'", "it's", dialectOf("Grafana"))).toBe("quote");
    expect(fails("x = '$service'", "a\nb")).toBe("quote");
    expect(fails("rate(x[$service])", "5m", prom)).toBe("accepted");
  });
  it("an apostrophe in a comment does not open a text", () => {
    expect(() => expandExpression("-- it's here\nSELECT $service", all("1 OR 1"), sql)).toThrow(VariableError);
    expect(() => expandExpression("/* it's */ SELECT $service", all("1 OR 1"), sql)).toThrow(VariableError);
  });
  it("only touches names it knows, and whole names", () => {
    expect(expandExpression("$__rate_interval $1 $services ${service}x", all("web"), prom)).toBe("$__rate_interval $1 $services webx");
  });
  it("the filters take the value as it is", () => {
    const q = newQuery("logs");
    q.filters.service = "$service";
    q.filters.text = "cost $5 in ${service}";
    expect(expandQuery(q, all("it's $& me"), sql).filters).toMatchObject({ service: "it's $& me", text: "cost $5 in it's $& me" });
  });
});

describe("answers as the widget asks", () => {
  const table = (columns: string[], rows: (string | null)[][]): QueryResult & { type: "table" } => ({ type: "table", columns, rows, truncated: false });
  it("reads moments with and without a time zone", () => {
    expect(parseMoment("2026-11-18 14:00:00")).toBe(Date.UTC(2026, 10, 18, 14));
    expect(parseMoment("2026-11-18T14:00:00.250-03:00")).toBe(Date.UTC(2026, 10, 18, 17, 0, 0, 250));
    expect(parseMoment("2026-11-18 14:00:00+00")).toBe(Date.UTC(2026, 10, 18, 14));
    expect(parseMoment("2026-11-18")).toBe(Date.UTC(2026, 10, 18));
    expect(parseMoment("20261118")).toBeNull();
    expect(parseMoment("2026-13-45")).toBeNull();
  });
  it("a column of dates and the numeric ones become series, in order", () => {
    const got = tableToSeries(table(["day", "paid", "failed"], [["2026-01-02", "5", null], ["2026-01-01", "3.5", "1"]]))!;
    expect(got.map((s) => s.name)).toEqual(["paid", "failed"]);
    expect(got[0].points).toEqual([[Date.UTC(2026, 0, 1), 3.5], [Date.UTC(2026, 0, 2), 5]]);
    expect(got[1].points[1][1]).toBeNull();
  });
  it("a column of text separates the series", () => {
    const got = tableToSeries(table(["time", "status", "count"], [["1767225600", "paid", "5"], ["1767225600", "failed", "1"], ["1767225660", "paid", "6"]]))!;
    expect(got.map((s) => [s.name, s.points.length])).toEqual([["paid", 2], ["failed", 1]]);
    expect(got[0].points[0][0]).toBe(1_767_225_600_000);
  });
  it("without dates or numbers there is no chart", () => {
    expect(tableToSeries(table(["id", "total"], [["1767225600", "5"]]))).toBeNull();
    expect(tableToSeries(table(["time", "name"], [["2026-01-01", "a"]]))).toBeNull();
    expect(tableToSeries(table(["time", "n"], []))).toBeNull();
  });
  it("the first cell is the number; a big integer stays as text", () => {
    expect(toFigures(table(["n"], [["12.5"]]))).toEqual([{ name: "n", value: 12.5, unit: "none" }]);
    expect(toFigures(table(["id"], [["9007199254740993"]]))![0].value).toBe("9007199254740993");
    expect(toFigures(table(["v"], [["PostgreSQL 17"]]))![0].value).toBe("PostgreSQL 17");
    expect(toFigures(table(["v"], [[null]]))![0].value).toBeNull();
    expect(toFigures(table(["v"], []))).toEqual([]);
    expect(toFigures(table(["Replica_IO_State", "Seconds_Behind_Source"], [["Waiting", "4"]]))).toEqual([{ name: "Seconds_Behind_Source", value: 4, unit: "none" }]);
    expect(toFigures({ type: "series", series: [series("cpu", [[1, 10], [2, 20], [3, null]])] })![0].value).toBe(20);
    expect(toFigures({ type: "logs", lines: [] })).toBeNull();
  });
  it("offers only what the source answers", () => {
    expect(kindsFor(["metrics"])).toEqual(["series", "number", "table"]);
    expect(kindsFor(["alerts", "logs"])).toEqual(["logs", "alerts"]);
  });
});

describe("chart", () => {
  it("aligns moments, keeping gaps apart from moments of other series", () => {
    const [x, a, b] = alignSeries([series("a", [[1000, 1], [2000, null], [3000, 3]]), series("b", [[1500, 9]])]);
    expect(x).toEqual([1, 1.5, 2, 3]);
    expect(a).toEqual([1, undefined, null, 3]);
    expect(b).toEqual([undefined, 9, undefined, undefined]);
  });
  it("a long silence breaks the line", () => {
    const [x, a] = alignSeries([series("a", [[0, 1], [1000, 1], [2000, 1], [9000, 1]])]);
    expect(x).toEqual([0, 1, 2, 3, 9]);
    expect(a[3]).toBeNull();
  });
  it("draws the highest ones when there are too many", () => {
    const many = Array.from({ length: 30 }, (_, i) => series(`s${i}`, [[0, i]]));
    const { shown, hidden } = pickSeries(many);
    expect([shown.length, hidden, shown[0].name]).toEqual([MAX_DRAWN, 30 - MAX_DRAWN, `s${30 - MAX_DRAWN}`]);
  });
  it("a series keeps its colour when another leaves", () => {
    const before = assignSlots(new Map(), ["a", "b", "c"]);
    expect([...assignSlots(before, ["d", "b", "c"])]).toEqual([["b", 1], ["c", 2], ["d", 0]]);
  });
  it("names by the labels that differ", () => {
    expect(displayNames([series("up", [], { job: "x", host: "a" }), series("up", [], { job: "x", host: "b" }), series("one", [])])).toEqual(["up a", "up b", "one"]);
  });
  it("summarises and chooses the range", () => {
    expect(summarize(series("a", [[1, 2], [2, null], [3, 4]]))).toEqual({ last: 4, min: 2, max: 4, avg: 3 });
    expect(valueRange(40, 95, "percent")).toEqual([0, 100]);
    expect(valueRange(null, null, "none")).toEqual([0, 1]);
    expect(valueRange(20, 21, "none")[0]).toBeGreaterThan(19);
    expect(valueRange(-5, 5, "none")[0]).toBeLessThan(-5);
  });
  it("writes the units", () => {
    expect(formatValue(12.345, "percent")).toBe("12.3%");
    expect(formatValue(5 * 1024 * 1024, "bytesPerSecond")).toBe("5 MB/s");
    expect(formatValue(0.034, "seconds")).toBe("34 ms");
    expect(formatValue(3 * 86_400, "seconds")).toBe("3 d");
    expect(formatValue(12_900, "count")).toBe("12.9K");
    expect(formatValue(-2048, "bytes")).toBe("-2 KB");
    expect(formatValue(null, "bytes")).toBe("–");
  });
});

describe("grid", () => {
  const at = (id: string, x: number, y: number, w = 6, h = 4): Placed => ({ id, place: { x, y, w, h } });
  const apart = (list: Placed[]) => list.every((a, i) => list.slice(i + 1).every((b) => !collides(a.place, b.place)));
  const where = (list: Placed[], id: string) => list.find((i) => i.id === id)!.place;
  it("separates what overlaps after a merge and closes the holes", () => {
    const got = arrange([at("b", 0, 0), at("a", 0, 0), at("c", 6, 30), at("d", 11, 0, 99, 0)]);
    expect(apart(got)).toBe(true);
    expect(where(got, "a").y).toBe(0);
    expect(where(got, "d")).toMatchObject({ x: 0, w: 12, h: 2 });
  });
  it("the one being moved keeps its place and pushes the others", () => {
    const got = placeItem([at("a", 0, 0), at("b", 6, 0)], "b", { x: 0, y: 0, w: 6, h: 4 });
    expect([where(got, "b").y, where(got, "a").y]).toEqual([0, 4]);
    expect(movedItems([at("a", 0, 0), at("b", 6, 0)], got).map((i) => i.id).sort()).toEqual(["a", "b"]);
  });
  it("goes past the next one on the way down", () => {
    const got = placeItem([at("a", 0, 0), at("b", 0, 4)], "a", { x: 0, y: 5, w: 6, h: 4 });
    expect([where(got, "b").y, where(got, "a").y]).toEqual([0, 4]);
  });
  it("finds the first hole", () => {
    expect(freePlace([at("a", 0, 0)], { w: 6, h: 4 })).toMatchObject({ x: 6, y: 0 });
    expect(freePlace([at("a", 0, 0), at("b", 6, 0)], { w: 3, h: 2 })).toMatchObject({ x: 0, y: 4 });
    expect(freePlace([], { w: 3, h: 2 })).toMatchObject({ x: 0, y: 0 });
  });
  it("a narrow pane keeps the reading order", () => {
    const list = [at("a", 0, 0, 3, 2), at("b", 3, 0, 3, 3), at("c", 6, 0, 6, 4), at("d", 0, 4, 12, 4)];
    const two = narrow(list, 2);
    expect(apart(two)).toBe(true);
    expect(two.map((i) => [i.id, i.place.x, i.place.y, i.place.w])).toEqual([["a", 0, 0, 6], ["b", 6, 0, 6], ["c", 0, 3, 6], ["d", 0, 7, 12]]);
    expect(narrow(list, 1).map((i) => i.place.y)).toEqual([0, 2, 5, 9]);
  });
});

describe("refresh", () => {
  const request = { source: { type: "host", hostId: "h" }, query: newQuery(), range: { fromMs: 0, toMs: 1 }, maxPoints: 1, limit: 1 } as QueryRequest;
  const answer = (): QueryResult => ({ type: "logs", lines: [] });
  it("does not overlap, keeps the old data on failure and never connects by itself", async () => {
    const scope = effectScope();
    const q = scope.run(() => useWidgetQuery())!;
    let finish!: (r: QueryResult) => void;
    ipc.observeQuery.mockReturnValueOnce(new Promise((r) => (finish = r)));
    const first = q.run(request, "replace");
    await q.run(request, "auto");
    await q.run(request, "manual");
    expect(ipc.observeQuery).toHaveBeenCalledTimes(1);
    expect(ipc.observeQuery.mock.calls[0][1]).toBe(true);
    finish(answer());
    await first;
    expect(q.loaded.value?.result.type).toBe("logs");
    ipc.observeQuery.mockRejectedValueOnce({ code: "network", message: "down", detail: null });
    await q.run(request, "auto");
    expect(ipc.observeQuery.mock.calls[1][1]).toBe(false);
    expect([q.error.value?.code, q.loaded.value?.result.type, q.busy.value]).toEqual(["network", "logs", false]);
    scope.stop();
  });
  it("another query cancels the previous, whose answer no longer counts; so does closing", async () => {
    const scope = effectScope();
    const q = scope.run(() => useWidgetQuery())!;
    let late!: (r: QueryResult) => void;
    ipc.observeQuery.mockReturnValueOnce(new Promise((r) => (late = r))).mockResolvedValueOnce({ type: "alerts", alerts: [] }).mockReturnValueOnce(new Promise(() => undefined));
    const old = q.run(request, "replace");
    await q.run(request, "replace");
    late(answer());
    await old;
    expect(q.loaded.value?.result.type).toBe("alerts");
    expect(ipc.opCancel).toHaveBeenCalledWith(ipc.observeQuery.mock.calls[0][2]);
    void q.run(request, "replace");
    scope.stop();
    expect(ipc.opCancel).toHaveBeenLastCalledWith(ipc.observeQuery.mock.calls[2][2]);
  });
  it("the clock stops out of sight and catches up on return", async () => {
    vi.useFakeTimers();
    const fire = vi.fn();
    const active = ref(true);
    const scope = effectScope();
    scope.run(() => useRefreshClock(ref(30), active, fire));
    vi.advanceTimersByTime(60_000);
    expect(fire).toHaveBeenCalledTimes(2);
    active.value = false;
    await nextTick();
    vi.advanceTimersByTime(300_000);
    expect(fire).toHaveBeenCalledTimes(2);
    active.value = true;
    await nextTick();
    vi.advanceTimersByTime(0);
    expect(fire).toHaveBeenCalledTimes(3);
    scope.stop();
    vi.advanceTimersByTime(300_000);
    expect(fire).toHaveBeenCalledTimes(3);
    vi.useRealTimers();
    expect(untilNext(1000, 30, 11_000)).toBe(20_000);
  });
});

describe("sources and templates", () => {
  it("knows when the token would travel in the open", () => {
    const at = (url: string, hostId: string | null = null) => sendsInClear({ ...newSource(), url, hostId }, true);
    expect(at("http://prom.example.com")).toBe(true);
    expect([at("https://prom.example.com"), at("http://localhost:9090"), at("http://127.0.0.1:9090"), at("http://[::1]:9090"), at("http://10.0.0.1", "h")]).toEqual([false, false, false, false, false]);
    expect(at("http://localhost.example.com")).toBe(true);
    expect(sendsInClear({ ...newSource(), url: "http://prom.example.com" }, false)).toBe(false);
  });
  it("checks the address and drops what the kind does not use", () => {
    expect([urlProblem(""), urlProblem("ftp://x"), urlProblem("https://a:b@x"), urlProblem("http://x:1/y")]).toEqual(["required", "invalid", "credentials", null]);
    const saved = tidySource({ ...newSource("gcp"), url: "http://old", hostId: "h", username: "u", options: { ...newSource().options, projectId: " p ", region: "us" } });
    expect(saved).toMatchObject({ url: "", hostId: null, username: "", options: { projectId: "p", region: "" } });
  });
  const title = (k: string) => k;
  it("leaves out what the source does not have, without holes", () => {
    const { widgets } = hostPlan({ type: "host", hostId: "h" }, new Set(["cpu", "containers"]), title, "h");
    expect(widgets.map((w) => [w.kind, w.query.preset, w.place.y])).toEqual([["number", "cpu", 0], ["table", "containers", 0], ["series", "cpu", 2]]);
    expect(databasePlan({ type: "database", connectionId: "d" }, new Set(["locks"]), title, null).widgets).toHaveLength(1);
  });
  it("a web service joins the check with the errors and logs of the variable", () => {
    const { widgets, variables } = servicePlan({ check: { type: "source", sourceId: "c" }, checkPresets: new Set(["status", "responseTime"]), telemetry: { type: "source", sourceId: "n" }, telemetryPresets: new Set(["latency"]), signals: ["logs", "errors"], service: "shop", hostId: null }, title);
    expect(widgets.map((w) => w.kind)).toEqual(["number", "series", "series", "errors", "logs"]);
    expect(widgets.slice(2).every((w) => w.query.filters.service === "$service")).toBe(true);
    expect(widgets.some((w, i) => widgets.some((o, j) => i !== j && collides(w.place, o.place)))).toBe(false);
    expect(variables[0]).toMatchObject({ name: "service", value: "shop" });
  });
});

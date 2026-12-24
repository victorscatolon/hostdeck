import { mount } from "@vue/test-utils";
import { createPinia, setActivePinia } from "pinia";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { EditorState } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import { defineComponent, h } from "vue";
import PickDatabaseDialog from "@/dialogs/PickDatabaseDialog.vue";
import { i18n } from "@/i18n";
import type { DbConnection } from "@/ipc/bindings/DbConnection";
import { BaseFile } from "@/lib/notes/base/edit";
import { setProperty } from "@/lib/notes/base/property";
import { forgetNotes } from "@/lib/notes/lock";
import { rememberedHeights, VueWidget } from "@/lib/notes/markdown/live/widget";
import { liveHost, type LiveHost } from "@/lib/notes/markdown/live/host";
import { Properties } from "@/lib/notes/markdown/properties";
import { mergeProperties } from "@/lib/notes/templates";
import { useEntities } from "@/stores/entities";

const RISKY = ["zip: 01310", "account: 12345678901234567890", "phone: +5511999990000", "day: 2026-01-02", "exp: 1e5", "yes: yes", "no: No", "hex: 0x1F", "oct: 0o17", "price: 1.50", "single: 'it''s'", 'double: "a\\u0041"', "spaced:    1   # note", "null: ~", "empty:", "inf: .inf", "007: bond", "flow: [ 01,  +2 , '3' ]", "map: { a: 007,b: 1 }", "list:\n- 010\n-   'x'  # c", "deep:\n    x: 01\n    # inside\n    y: [1,2]", "text: |\n  one\n\n  two", "fold: >-\n  a\n  b", "tagged: !!str 012", "anchor: &a 010", "url: http://a.example/#x", "# comment\nafter: 1", "wrapped: a\n  b"];
/** Repeatable, so that a failure can be looked at. */
function random(seed: number) {
  let s = seed;
  return (n: number) => {
    s = (Math.imul(s, 1103515245) + 12345) & 0x7fffffff;
    return Math.floor((s / 0x80000000) * n);
  };
}
function documents(run: (parts: string[], at: number, seed: number) => void) {
  for (let seed = 1; seed <= 300; seed++) {
    const next = random(seed);
    const pool = [...RISKY];
    const parts = Array.from({ length: 2 + next(8) }, () => pool.splice(next(pool.length), 1)[0]);
    if (parts.some((p) => p.startsWith("anchor")) && next(2)) parts.push("alias: *a");
    parts.splice(next(parts.length + 1), 0, "target: 1");
    // The alias has to come after its anchor, and stays last.
    run(parts, parts.indexOf("target: 1"), seed);
  }
}
/** The line break before the closing `---` is not part of the last property. */
const closed = (text: string) => (text.endsWith("\n") ? text : `${text}\n`);
const put = (parts: string[], at: number, text: string) => parts.map((p, i) => (i === at ? text : p)).join("\n") + "\n";

describe("editing one property leaves the others as they are written", () => {
  it("in random documents", () => {
    documents((parts, at, seed) => {
      const edit = (change: (p: Properties) => boolean) => {
        const p = Properties.parse(parts.join("\n"))!;
        expect(change(p), String(seed)).toBe(true);
        return closed(p.toString());
      };
      expect(edit((p) => p.set("target", "0123"))).toBe(put(parts, at, 'target: "0123"'));
      expect(edit((p) => p.set("target", ["a", "02"]))).toBe(put(parts, at, 'target:\n  - a\n  - "02"'));
      expect(edit((p) => p.rename("target", "other"))).toBe(put(parts, at, "other: 1"));
      expect(edit((p) => p.remove("target"))).toBe(closed(parts.filter((_, i) => i !== at).join("\n")));
      expect(edit((p) => p.set("added", true))).toBe(`${parts.join("\n")}\nadded: true\n`);
      const crlf = (s: string) => s.replaceAll("\n", "\r\n");
      expect(setProperty(crlf(`---\n${parts.join("\n")}\n---\nBody\n`), "target", 2), String(seed)).toBe(crlf(`---\n${put(parts, at, "target: 2")}---\nBody\n`));
    });
  });
  it("whichever is edited", () => {
    for (const [i, part] of RISKY.entries()) {
      const p = Properties.parse(RISKY.join("\n"))!;
      const { name, complex } = p.list()[i];
      if (!complex && p.set(name, "new")) for (const other of RISKY) if (other !== part) expect(p.toString(), `${name}: ${other}`).toContain(other);
      expect(p.list().map((x) => x.name)).toEqual(Properties.parse(RISKY.join("\n"))!.list().map((x) => x.name));
    }
  });
  it("in lists, one item at a time", () => {
    const p = Properties.parse("a: [ 01,  '2' ] # c\nb:\n- 010\n# about x\n-   'x'  # c")!;
    p.set("a", ["01", "2", "03, 4"]);
    p.set("b", ["x", "yes"]);
    expect(p.toString()).toBe("a: [ 01,  '2', \"03, 4\" ] # c\nb:\n# about x\n-   'x'  # c\n- \"yes\"\n");
  });
  it("in one line of `{...}`", () => {
    const p = Properties.parse("{ zip: 01310, b: 2 }")!;
    p.set("b", "x, y");
    p.set("c", 3);
    p.remove("zip");
    expect(p.toString()).toBe('{ b: "x, y", c: 3 }');
  });
  it("refuses what would change another one", () => {
    const p = Properties.parse("a: &x 1\nb: *x")!;
    expect([p.set("a", 2), p.remove("a"), p.set("b", 3)]).toEqual([false, false, true]);
    expect(p.toString()).toBe("a: &x 1\nb: 3");
  });
  it("shows what is written, and writes text as text", () => {
    const shown = (yaml: string) => Properties.parse(yaml)!.list({ v: "number" }).map((p) => [p.kind, p.text]);
    expect(["v: 01310", "v: 12345678901234567890", "v: +55", "v: 1e5", "v: 0x1F", "v: 1.50", "v: 12"].flatMap(shown)).toEqual([
      ["text", "01310"], ["text", "12345678901234567890"], ["text", "+55"], ["text", "1e5"], ["text", "0x1F"], ["number", "1.50"], ["number", "12"],
    ]);
    for (const text of ["5", "01", "+5", "1e5", "0x1F", "true", "yes", "null", "~", "1.5"]) {
      const p = Properties.parse("")!;
      p.set("v", text);
      expect(p.toString()).toBe(`v: "${text}"\n`);
      expect(p.list()[0]).toMatchObject({ kind: "text", value: text });
    }
  });
});

describe("properties of a template", () => {
  it("are copied, and those of the note stay as they are written", () => {
    documents((parts, at, seed) => {
      const note = (s: string) => `---\n${s}\n---\nBody`;
      expect(mergeProperties(note(parts.join("\n")), "---\ntarget: 9\ncode: 007 # t\nmany:\n  - 01\n---\n"), String(seed)).toBe(note(`${parts.join("\n")}\ncode: 007 # t\nmany:\n  - 01`));
      expect(mergeProperties(note(put(parts, at, "target:").trimEnd()), "---\ntarget: 007\n---\n"), String(seed)).toBe(note(put(parts, at, "target: 007").trimEnd()));
    });
  });
  it("joins lists with the items as they are written, with the line breaks of the note", () => {
    expect(mergeProperties("---\r\nzip: 01310\r\nids: [ 01 ]\r\ntags:\r\n- a # c\r\n---\r\nB", "---\nids:\n  - 02\ntags: [a, '3']\n---\n")).toBe("---\r\nzip: 01310\r\nids: [ 01, 02 ]\r\ntags:\r\n- a # c\r\n- '3'\r\n---\r\nB");
  });
});

describe("visual editor of a base", () => {
  const VIEWS = "views:\n  - type: table\n    name: 'One'   # first\n    limit: 0010\n    order: [ file.name,  status ]\n  - type: cards\n    size: +05\n    name: Two\n    sort:\n    - property: a # c\n      direction: ASC\n";
  /** What is new follows the indentation of the file, which here is random. */
  const flat = (text: string) => text.replace(/^ +/gm, "");
  it("does not rewrite the rest", () => {
    for (let seed = 1; seed <= 150; seed++) {
      const next = random(seed);
      const pool = RISKY.filter((p) => !p.startsWith("anchor"));
      const pick = () => Array.from({ length: 1 + next(4) }, () => `${pool.splice(next(pool.length), 1)[0]}\n`).join("");
      const [before, after] = [pick(), pick()];
      const edit = (change: (f: BaseFile) => void) => {
        const f = BaseFile.parse(before + VIEWS + after)!;
        change(f);
        const text = f.toString();
        expect(text.startsWith(before) || text.includes(`filters:`), String(seed)).toBe(true);
        expect(text.includes(before) && text.endsWith(after), String(seed)).toBe(true);
        expect(BaseFile.parse(text)).not.toBeNull();
        return text.slice(text.indexOf("views:"), text.length - after.length);
      };
      expect(edit((f) => f.setView(1, "name", "New"))).toBe(VIEWS.replace("Two", "New"));
      expect(edit((f) => f.setColumns(0, ["file.name", "note.status", "note.x"]))).toBe(VIEWS.replace("status ]", "status, x ]"));
      expect(flat(edit((f) => f.setColumns(1, ["note.x"])))).toBe(flat(`${VIEWS}    order:\n      - x\n`));
      expect(flat(edit((f) => f.setSort(1, [{ property: "note.a", desc: false }, { property: "note.b", desc: true }])))).toBe(flat(`${VIEWS}    - property: b\n      direction: DESC\n`));
      expect(edit((f) => f.removeView(0))).toBe(`views:\n${VIEWS.slice(VIEWS.indexOf("  - type: cards"))}`);
      expect(flat(edit((f) => f.addView("list", "3")))).toBe(flat(`${VIEWS}  - type: list\n    name: "3"\n`));
      expect(edit((f) => f.setFilters(null, "or", [{ kind: "expression", text: "a > 01" }]))).toBe(VIEWS);
      expect(flat(edit((f) => f.setFilters(0, "and", [{ kind: "expression", text: "a > 01" }])))).toBe(flat(VIEWS.replace("status ]\n", "status ]\n    filters:\n      and:\n        - a > 01\n")));
    }
  });
});

describe("heights of the widgets", () => {
  beforeEach(() => setActivePinia(createPinia()));
  it("keep no text of the note, and go when the vault locks", () => {
    let resized = () => {};
    vi.stubGlobal("ResizeObserver", class { constructor(run: () => void) { resized = run; } observe() {} disconnect() {} });
    const host = { appContext: mount({ render: () => null }).vm.$.appContext, context: {} } as unknown as LiveHost;
    const view = new EditorView({ state: EditorState.create({ extensions: liveHost.of(host) }) });
    const widget = new VueWidget({ component: defineComponent({ props: { source: String }, render: () => h("p") }), props: { source: "secret words" }, block: true });
    const dom = widget.toDOM(view);
    Object.defineProperty(dom, "offsetHeight", { value: 42 });
    resized();
    expect(widget.estimatedHeight).toBe(42);
    expect(rememberedHeights()).toEqual([expect.any(Number)]);
    forgetNotes();
    expect(rememberedHeights()).toEqual([]);
    view.destroy();
    vi.unstubAllGlobals();
  });
});

describe("commands of a note on a database", () => {
  const open = (count: number, props: object) => {
    setActivePinia(createPinia());
    useEntities().lists.dbConnection = Array.from({ length: count }, (_, i) => ({ id: `d${i}`, name: `db ${i}`, driver: "sqlite", hostId: null }) as unknown as DbConnection);
    return mount(PickDatabaseDialog, { props, global: { plugins: [i18n], stubs: { UiDialog: { template: "<div><slot /><slot name='footer' /></div>" }, EnvBadge: true, BrandIcon: true } } });
  };
  const checked = (w: ReturnType<typeof open>) => w.findAll<HTMLInputElement>("input[type=radio]").filter((r) => r.element.checked).length;
  it("shows them, and chooses nothing when there is a choice", () => {
    const sql = { name: "Note", text: "drop table x;\nselect 1" };
    const w = open(2, { sql });
    expect(w.get("pre").text()).toBe(sql.text);
    expect(checked(w)).toBe(0);
    expect(w.findAll("button").slice(-2).every((b) => b.attributes("disabled") !== undefined)).toBe(true);
    expect(checked(open(1, { sql }))).toBe(1);
    expect(open(2, { file: { side: { type: "local" }, path: "a.sql" } }).find("pre").exists()).toBe(false);
  });
});

import { EditorState, type StateCommand } from "@codemirror/state";
import { ensureSyntaxTree, syntaxTree } from "@codemirror/language";
import { createApp } from "vue";
import { describe, expect, it, vi } from "vitest";
vi.mock("@tauri-apps/plugin-opener", () => ({ openUrl: vi.fn() }));
import { classifyUrl, entityLink, imageSize, splitTarget, targetLabel } from "@/lib/notes/markdown/links";
import { insertLink, linkAt, noteKeys, toggleMark, toggleTasks } from "@/lib/notes/markdown/live/commands";
import { noteExtensions } from "@/lib/notes/markdown/live/setup";
import type { LiveHost } from "@/lib/notes/markdown/live/host";
import { convertValue, innerYaml, Properties, wrapYaml } from "@/lib/notes/markdown/properties";
import { outlineOf } from "@/lib/notes/outline";

const host = { appContext: createApp({})._context, context: {}, follow: vi.fn(), preview: vi.fn() } as unknown as LiveHost;
const slash = {} as Parameters<typeof noteExtensions>[2];
/** `|` marks the cursor; two of them mark a selection. */
function start(marked: string): EditorState {
  const parts = marked.split("|");
  const doc = parts.join("");
  const anchor = parts[0].length;
  const head = parts.length > 2 ? anchor + parts[1].length : anchor;
  const state = EditorState.create({ doc, selection: { anchor, head }, extensions: noteExtensions(host, true, slash) });
  ensureSyntaxTree(state, doc.length, 5000);
  return state;
}
function shown(state: EditorState): string {
  const { from, to, empty } = state.selection.main;
  const doc = state.doc.toString();
  return empty ? `${doc.slice(0, from)}|${doc.slice(from)}` : `${doc.slice(0, from)}|${doc.slice(from, to)}|${doc.slice(to)}`;
}
function run(marked: string, command: StateCommand): string {
  let state = start(marked);
  command({ state, dispatch: (tr) => (state = tr.state) });
  return shown(state);
}
const key = (name: string, shift = false) => {
  const binding = noteKeys.find((k) => k.key === name)!;
  return (shift ? binding.shift : binding.run) as unknown as StateCommand;
};

describe("editing commands", () => {
  it("puts marks on the word or the selection and takes them off", () => {
    expect(run("a wo|rd b", toggleMark("**"))).toBe("a **wo|rd** b");
    expect(run("a **wo|rd** b", toggleMark("**"))).toBe("a wo|rd b");
    expect(run("a | word |b", toggleMark("**"))).toBe("a  **|word|** b");
    expect(run("|**word**|", toggleMark("**"))).toBe("|word|");
    expect(run("x **|bold|** y", toggleMark("*"))).toBe("x ***|bold|*** y");
    expect(run("x ***|bold|*** y", toggleMark("*"))).toBe("x **|bold|** y");
  });
  it("makes links from text and from addresses", () => {
    expect(run("see |site| now", insertLink)).toBe("see [site](|) now");
    expect(run("|https://a.example/x|", insertLink)).toBe("[|](https://a.example/x)");
  });
  it("toggles tasks", () => {
    expect(run("- [ ] a|", toggleTasks)).toBe("- [x] a|");
    expect(run("- [x] a|", toggleTasks)).toBe("- [ ] a|");
    expect(run("- a|", toggleTasks)).toBe("- [ ] a|");
    expect(run("text|", toggleTasks)).toBe("- [ ] text|");
    expect(run("|- [ ] a\n- [ ] b|", toggleTasks)).toBe("|- [x] a\n- [x] b|");
  });
  it("moves items and goes through the cells with Tab", () => {
    expect(run("- a\n- b|", key("Tab"))).toBe("- a\n\t- b|");
    expect(run("- a\n\t- b|", key("Tab", true))).toBe("- a\n- b|");
    expect(run("text|", key("Tab"))).toBe("text\t|");
    const doc = "| a | b |\n|---|---|\n| 1 | 2 |";
    let state = start("").update({ changes: { from: 0, insert: doc }, selection: { anchor: 3 } }).state;
    ensureSyntaxTree(state, doc.length, 5000);
    const press = (shift = false) => {
      key("Tab", shift)({ state, dispatch: (tr) => (state = tr.state) });
      return state.selection.main.head;
    };
    expect(press()).toBe(doc.indexOf("b"));
    expect(press(true)).toBe(doc.indexOf("a"));
  });
  it("finds the link under the cursor", () => {
    const at = (marked: string) => {
      const state = start(marked);
      return linkAt(state, state.selection.main.head);
    };
    expect(at("a [[No|te#Part]] b")).toEqual({ type: "note", target: "Note#Part" });
    expect(at("a [te|xt](<my note.md>) b")).toEqual({ type: "note", target: "my note.md" });
    expect(at("a https://a.ex|ample b")).toEqual({ type: "external", url: "https://a.example" });
    expect(at("pla|in")).toBeNull();
  });
});

describe("links", () => {
  it("never lets another scheme out", () => {
    for (const url of ["javascript:alert(1)", "file:///c:/x", "\\\\server\\share", "//evil.example", "JaVaScRiPt:x", "data:text/html,x", "portopus://run/x"]) expect(classifyUrl(url).type).toBe("blocked");
    expect(classifyUrl("mailto:a@b.example").type).toBe("external");
    expect(classifyUrl("www.a.example")).toEqual({ type: "external", url: "https://www.a.example" });
    expect(classifyUrl("portopus://host/a%20b")).toEqual({ type: "entity", kind: "host", id: "a b" });
    // Written before the app was renamed.
    expect(classifyUrl("hostdeck://host/a")).toEqual({ type: "entity", kind: "host", id: "a" });
    expect(classifyUrl("my%20note.md#A%20part")).toEqual({ type: "note", target: "my note.md#A part" });
  });
  it("reads targets and sizes", () => {
    expect(splitTarget("a/b#c#d")).toEqual({ path: "a/b", subpath: "#c#d" });
    expect(targetLabel("a/b.md#c#d")).toBe("a/b > c > d");
    expect(imageSize("300x200")).toEqual({ width: 300, height: 200 });
    expect(imageSize("a cat")).toBeNull();
    expect(classifyUrl(/\((.*)\)/.exec(entityLink("host", "h 1", "web [1]"))![1])).toEqual({ type: "entity", kind: "host", id: "h 1" });
  });
});

describe("properties", () => {
  const SOURCE = "---\n# first\nzeta: 1 # one\nalpha: \"quoted\"\n\ntags:\n  - a # keep\n  - b\nwhen: 2026-01-02\nnested:\n  x: 1\n---";
  const edit = (change: (p: Properties) => void) => {
    const p = Properties.parse(innerYaml(SOURCE))!;
    change(p);
    return wrapYaml(p.toString());
  };
  it("keeps what is not edited byte by byte", () => {
    expect(edit(() => undefined)).toBe(SOURCE);
    expect(edit((p) => p.set("zeta", 2))).toBe(SOURCE.replace("zeta: 1", "zeta: 2"));
    expect(edit((p) => p.set("tags", ["a", "c"]))).toBe(SOURCE.replace("- b", "- c"));
    expect(edit((p) => p.set("tags", []))).toBe(SOURCE.replace("tags:\n  - a # keep\n  - b", "tags: []"));
    expect(edit((p) => p.rename("alpha", "beta"))).toBe(SOURCE.replace("alpha", "beta"));
    expect(edit((p) => p.remove("alpha"))).toBe(SOURCE.replace('alpha: "quoted"\n', ""));
    expect(edit((p) => p.set("new", "x: y"))).toBe(SOURCE.replace(/---$/, 'new: "x: y"\n---'));
  });
  it("types the values, and the declared type only counts when it fits", () => {
    const kinds = (types = {}) => Object.fromEntries(Properties.parse(innerYaml(SOURCE))!.list(types).map((p) => [p.name, p.kind]));
    expect(kinds()).toEqual({ zeta: "number", alpha: "text", tags: "tags", when: "date", nested: "text" });
    expect(kinds({ alpha: "number", when: "text" })).toMatchObject({ alpha: "text", when: "text" });
    expect(Properties.parse(innerYaml(SOURCE))!.list().find((p) => p.name === "nested")!.complex).toBe(true);
  });
  it("refuses a name in use and YAML that is not valid", () => {
    edit((p) => expect(p.rename("alpha", "zeta")).toBe(false));
    for (const yaml of ["a: [1", "a: 1\na: 2", "- a", "text"]) expect(Properties.parse(yaml)).toBeNull();
    expect(Properties.parse("")!.list()).toEqual([]);
  });
  it("keeps numbers that do not fit and names of the prototype", () => {
    expect(Properties.parse("n: 12345678901234567890")!.list()[0].value).toBe("12345678901234567890");
    expect(Properties.parse("constructor: a\n__proto__: b")!.list().map((p) => p.kind)).toEqual(["text", "text"]);
  });
  it("converts between types", () => {
    expect(convertValue("a", "list")).toEqual(["a"]);
    expect(convertValue("12", "number")).toBe(12);
    expect(convertValue("x", "number")).toBeNull();
    expect(convertValue("2026-01-02", "datetime")).toBe("2026-01-02T00:00");
  });
});

describe("outline", () => {
  const body = "---\na: 1\n---\n# One *x*\n\n```sh\n# not this\n```\n\n## Two\n\ntext\n";
  it("lists the headings with their lines", () => {
    expect(outlineOf(body)).toEqual([{ level: 1, text: "One x", line: 4 }, { level: 2, text: "Two", line: 10 }]);
  });
  it("gives the same in a big note", () => {
    const big = `${body}\n${"word ".repeat(50_000)}\n\n# Last\n`;
    expect(outlineOf(big)).toEqual([...outlineOf(body), { level: 1, text: "Last", line: 16 }]);
  });
});

describe("incremental parsing", () => {
  it("sees the properties when the closing line is typed last", () => {
    let state = start(`---\na: 1\n\n${"text here\n\n".repeat(200)}|`);
    expect(syntaxTree(state).topNode.firstChild?.name).not.toBe("Frontmatter");
    state = state.update({ changes: { from: 9, insert: "---" } }).state;
    ensureSyntaxTree(state, state.doc.length, 5000);
    expect(syntaxTree(state).topNode.firstChild?.name).toBe("Frontmatter");
    state = state.update({ changes: { from: 9, to: 12 } }).state;
    ensureSyntaxTree(state, state.doc.length, 5000);
    expect(syntaxTree(state).topNode.firstChild?.name).not.toBe("Frontmatter");
  });
});

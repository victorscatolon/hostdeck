import { flushPromises, mount } from "@vue/test-utils";
import { createPinia, setActivePinia } from "pinia";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { NoteTarget } from "@/ipc/bindings/NoteTarget";

const ipc = vi.hoisted(() => ({ openUrl: vi.fn(() => Promise.resolve()), bodies: new Map<string, string>() }));
vi.mock("@tauri-apps/plugin-opener", () => ({ openUrl: ipc.openUrl }));
vi.mock("@/ipc/commands", async (original) => ({
  ...(await original<object>()),
  notesResolve: (_: string, __: string | null, targets: string[]): Promise<(NoteTarget | null)[]> =>
    Promise.resolve(targets.map((t) => {
      const [file, sub] = t.split("#");
      const path = file.replace(/\.md$/, "");
      return ipc.bodies.has(path) ? { item: { type: "note", id: path }, path, subpath: sub ? `#${sub}` : null, subpathFound: true } : null;
    })),
  noteGet: (id: string) => Promise.resolve({ meta: { id, name: id, notebookId: "nb", format: "markdown" }, body: ipc.bodies.get(id), revision: "1" }),
}));
import { i18n } from "@/i18n";
import MarkdownView from "@/components/notes/editor/MarkdownView.vue";
import { forgetNotes } from "@/lib/notes/lock";
import { useNotes } from "@/stores/notes";
import { useUi } from "@/stores/ui";

const view = async (body: string, props: object = {}) => {
  const w = mount(MarkdownView, { props: { body, noteId: "me", notebookId: "nb", ...props }, global: { plugins: [i18n] } });
  await flushPromises();
  await new Promise((r) => setTimeout(r, 30));
  await flushPromises();
  return w;
};
beforeEach(() => {
  setActivePinia(createPinia());
  ipc.openUrl.mockClear();
  ipc.bodies.set("A", "# One\n\naaa\n\n## Two\n\nbbb ^b1\n\n# Three\n\nccc").set("Loop", "loop ![[Loop]]");
  const notes = [...ipc.bodies.keys()].map((id) => ({ id, name: id, path: id, notebookId: "nb", format: "markdown", trashedAt: null }));
  useNotes().trees = new Map([["nb", { folders: [], files: [], notes } as never]]);
});

describe("reading", () => {
  it("draws the blocks and hides the marks", async () => {
    const w = await view("# Ti *x*\n\na **b** ==c== `d` ~~e~~ \\*\nnew ^id\n\n- [x] done\n- [ ] open\n\n> q\n> r\n\n|a|b|\n|:-:|-|\n|1||\n\n%%gone%%");
    expect(w.get("h1").html()).toContain("<em>x</em>");
    expect(w.get("p").text()).toBe("a b c d e *new");
    expect(w.findAll("p")[0].findAll("br")).toHaveLength(1);
    expect(w.findAll("li input").map((i) => (i.element as HTMLInputElement).checked)).toEqual([true, false]);
    expect(w.get("blockquote").text()).toBe("qr");
    expect(w.findAll("td").map((c) => c.text())).toEqual(["1", ""]);
    expect(w.text()).not.toContain("gone");
    expect(w.findAll("li").map((x) => x.text())).toEqual(["done", "open"]);
  });
  it("shows hostile HTML as text", async () => {
    const w = await view('<img src=x onerror=alert(1)> <b>ok</b> <b onclick="x()">no</b>\n\n<script>alert(1)</script>\n\n<details>\n<summary>S</summary>\n\n**in**\n\n</details>\n\nafter\n\n[j](javascript:alert(1)) [f](file:///etc/passwd)');
    expect(w.find("img, script, [onclick]").exists()).toBe(false);
    expect(w.text()).toContain("<script>alert(1)</script>");
    expect(w.find("b").text()).toBe("ok");
    expect(w.get("details").text()).toContain("in");
    expect(w.get("details").text()).not.toContain("after");
    expect(w.findAll("a")).toHaveLength(0);
    expect(w.findAll(".md-blocked")).toHaveLength(2);
  });
  it("opens the web only after a click, and never loads remote images", async () => {
    const w = await view("[x](https://a.b/c) <me@x.org> ![alt](https://evil/x.png)");
    expect(w.find("img").exists()).toBe(false);
    expect(ipc.openUrl).not.toHaveBeenCalled();
    await w.findAll("a")[0].trigger("click");
    await w.findAll("a")[1].trigger("click");
    expect(ipc.openUrl.mock.calls).toEqual([["https://a.b/c"], ["mailto:me@x.org"]]);
  });
  it("marks links without a destination", async () => {
    const w = await view("[[A]] [[B|other]] [z](A.md)");
    expect(w.findAll("a").map((a) => [a.text(), a.classes("md-unresolved")])).toEqual([["A", false], ["other", true], ["z", false]]);
  });
  it("embeds a note, a section and a block, without repeating itself", async () => {
    expect((await view("![[A#Two]]")).get(".md-embed .md").text()).toBe("Twobbb");
    expect((await view("![[A#^b1]]")).get(".md-embed .md").text()).toBe("bbb");
    const loop = await view("![[Loop]]");
    expect(loop.findAll(".md-embed")).toHaveLength(1);
  });
  it("numbers footnotes by use", async () => {
    const w = await view("a[^z] b^[inl] c[^z] d[^none]\n\n[^z]: text");
    expect(w.findAll(".md-footnote-ref").map((x) => x.text())).toEqual(["1", "2", "1"]);
    expect(w.findAll(".md-footnotes li").map((x) => x.get("p").text())).toEqual(["text", "inl"]);
    expect(w.text()).toContain("[^none]");
  });
  it("draws callouts, closed when they ask to be", async () => {
    const w = await view("> [!warning]- Be *careful*\n> body\n>\n> - x");
    expect(w.get(".md-callout-title").text()).toBe("Be careful");
    const body = w.get<HTMLElement>(".md-callout-body");
    expect(body.element.style.display).toBe("none");
    await w.get(".md-callout-title").trigger("click");
    expect(body.element.style.display).toBe("");
    expect(body.get("li").text()).toBe("x");
    expect(body.get("p").element.childNodes[0].nodeName).toBe("#text");
  });
  it("a command only fills the dialog", async () => {
    const w = await view("```bash\nrm -rf x\n```\n\n```sql\nselect 1\n```\n\n```js\n1\n```");
    const ui = useUi();
    expect(ui.dialogs).toHaveLength(0);
    const buttons = w.findAll(".md-code button").filter((b) => !/Copy|Copiar/.test(b.attributes("aria-label")!));
    expect(buttons).toHaveLength(2);
    for (const b of buttons) await b.trigger("click");
    expect(ui.dialogs.map((d) => d.name)).toEqual(["runSnippet", "pickDatabase"]);
    expect(ui.dialogs[0].props).toMatchObject({ snippet: { body: "rm -rf x" }, hostIds: [] });
    ui.open("pickDatabase", { sql: { name: "x", text: "y" } });
    forgetNotes();
    expect(ui.dialogs).toHaveLength(1);
  });
  it("reports the position of a toggled task", async () => {
    const w = await view("x\r\n\r\n- [ ] a", { tasks: true });
    await w.get("li input").setValue(true);
    expect(w.emitted("toggleTask")).toEqual([[5, true]]);
  });
});

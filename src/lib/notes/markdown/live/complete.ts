/** Suggestions while typing: links, tags, hosts and databases, and the commands of `/`. */
import { autocompletion, pickedCompletion, snippet, type Completion, type CompletionContext, type CompletionResult } from "@codemirror/autocomplete";
import type { Extension } from "@codemirror/state";
import type { EditorView } from "@codemirror/view";
import { t } from "@/i18n";
import type { NoteItemRef } from "@/ipc/bindings/NoteItemRef";
import { noteAnchors, notesLinkText, notesTags } from "@/ipc/commands";
import { useEntities } from "@/stores/entities";
import { useNotes } from "@/stores/notes";
import { useUi } from "@/stores/ui";
import { formatMoment } from "../../dates";
import { entityLink } from "../links";
import { headingKey, scanNote } from "../scan";
import { ancestor } from "./commands";
import { onNotesLock } from "../../lock";
import { liveHost } from "./host";

const LITERAL = /^(FencedCode|CodeBlock|InlineCode|Frontmatter|InlineMath|BlockMath|NoteComment|NoteCommentBlock|HTMLBlock|URL)$/;
const EXTENSION = { markdown: "", canvas: ".canvas", base: ".base" };

/** Replaces up to the `]]` that may already be there. */
function close(view: EditorView, completion: Completion, from: number, to: number, text: string, open = false) {
  const { state } = view;
  const end = state.sliceDoc(to, to + 2) === "]]" ? to + 2 : to;
  const insert = open ? text : `${text}]]`;
  view.dispatch({ changes: { from, to: open ? to : end, insert }, selection: { anchor: from + insert.length }, annotations: pickedCompletion.of(completion), userEvent: "input.complete" });
}
/** The text of the link depends on what else has the same name, which the core knows. */
const applyItem = (item: NoteItemRef, alias = "") => (view: EditorView, completion: Completion, from: number, to: number) => {
  const { doc } = view.state;
  void notesLinkText(view.state.facet(liveHost).context.noteId, item).then(
    (text) => view.state.doc === doc && close(view, completion, from, to, alias ? `${text}|${alias}` : text),
    useUi().fail,
  );
};

let cached: { trees: unknown; notebookId: string; options: Completion[] } | undefined;
function names(notebookId: string): Completion[] {
  const notes = useNotes();
  if (cached?.trees === notes.trees && cached.notebookId === notebookId) return cached.options;
  const tree = notes.trees.get(notebookId);
  const options: Completion[] = [];
  for (const n of tree?.notes ?? []) {
    if (n.trashedAt !== null) continue;
    const item: NoteItemRef = { type: "note", id: n.id };
    const folder = n.path.split("/").slice(0, -1).join("/");
    options.push({ label: n.name + EXTENSION[n.format], detail: folder || undefined, type: "note", apply: applyItem(item) });
    for (const a of n.aliases) options.push({ label: a, detail: t("notes.editor.complete.alias", { name: n.name }), type: "note", boost: -1, apply: applyItem(item, a) });
  }
  for (const f of tree?.files ?? []) if (f.trashedAt === null) options.push({ label: f.name, detail: t("notes.editor.complete.file"), type: "file", boost: -2, apply: applyItem({ type: "file", id: f.id }) });
  cached = { trees: notes.trees, notebookId, options };
  return options;
}

function localAnchors(text: string) {
  const { headings, blocks } = scanNote(text);
  return { headings: headings.map((h) => ({ level: h.level, text: h.raw })), blocks };
}

async function links(context: CompletionContext): Promise<CompletionResult | null> {
  const m = context.matchBefore(/\[\[[^[\]\n|]*$/);
  if (!m) return null;
  const host = context.state.facet(liveHost).context;
  const text = m.text.slice(2);
  const hash = text.indexOf("#");
  if (hash < 0) return { from: m.from + 2, options: names(host.notebookId), validFor: /^[^[\]\n|#]*$/ };
  const path = text.slice(0, hash).trim();
  const from = m.from + 2 + hash;
  let anchors: { headings: { level: number; text: string }[]; blocks: { id: string; line: number }[] };
  if (!path) anchors = localAnchors(context.state.doc.toString());
  else {
    const target = host.links.get(path);
    // Asked now, or not: the first time the answer takes a moment.
    const found = target === undefined ? await new Promise<ReturnType<typeof host.links.get>>((done) => {
      const off = host.links.onUpdate(() => (off(), done(host.links.get(path))));
      setTimeout(() => (off(), done(host.links.get(path))), 1000);
    }) : target;
    if (found?.item.type !== "note" || context.aborted) return null;
    anchors = await noteAnchors(found.item.id).catch(() => ({ headings: [], blocks: [] }));
  }
  const pick = (value: string) => (view: EditorView, c: Completion, a: number, b: number) => close(view, c, a, b, value);
  return {
    from,
    validFor: /^#[^[\]\n|]*$/,
    options: [
      ...anchors.headings.map((h, i) => ({ label: `#${h.text}`, detail: `H${h.level}`, type: "heading", boost: -i / 100, apply: pick(`#${headingText(h.text)}`) })),
      ...anchors.blocks.map((b) => ({ label: `#^${b.id}`, detail: t("notes.editor.complete.block"), type: "block", boost: -50, apply: pick(`#^${b.id}`) })),
    ],
  };
}
/** Without the characters that end a link; the case stays. */
const headingText = (text: string) => (headingKey(text) === text.toLowerCase() ? text : text.replace(/[#|^:%[\]\\]/g, " ").replace(/\s+/g, " ").trim());

let tags: { version: number; notebookId: string; options: Completion[] } | undefined;
onNotesLock(() => (cached = tags = undefined));
async function tagNames(context: CompletionContext): Promise<CompletionResult | null> {
  const m = context.matchBefore(/(?:^|\s)#[^\s#[\]]*$/);
  if (!m) return null;
  const from = m.from + m.text.indexOf("#");
  if (m.text.endsWith("#") && !context.explicit && from === context.state.doc.lineAt(from).from) return null;
  const { notebookId } = context.state.facet(liveHost).context;
  const { changes } = useNotes();
  if (tags?.version !== changes || tags.notebookId !== notebookId) {
    const list = await notesTags(notebookId).catch(() => []);
    tags = { version: changes, notebookId, options: list.map((x) => ({ label: `#${x.name}`, detail: String(x.count), type: "tag", boost: Math.min(x.count, 90) / 10 })) };
  }
  return { from, options: tags.options, validFor: /^#[^\s#[\]]*$/ };
}

function entities(context: CompletionContext): CompletionResult | null {
  const m = context.matchBefore(/(?:^|[\s(])@[\p{L}\p{N}._-]*$/u);
  if (!m) return null;
  const { lists } = useEntities();
  const option = (kind: "host" | "database", id: string, name: string, detail: string): Completion => ({
    label: `@${name}`, detail, type: kind,
    apply: (view, c, from, to) => {
      const insert = entityLink(kind, id, name);
      view.dispatch({ changes: { from, to, insert }, selection: { anchor: from + insert.length }, annotations: pickedCompletion.of(c), userEvent: "input.complete" });
    },
  });
  return {
    from: m.from + m.text.indexOf("@"),
    validFor: /^@[\p{L}\p{N}._-]*$/u,
    options: [
      ...lists.host.map((h) => option("host", h.id, h.name, t("notes.editor.complete.host"))),
      ...lists.dbConnection.map((d) => option("database", d.id, d.name, t("notes.editor.complete.database"))),
    ],
  };
}

/** Text inserted by each command; `${}` is where the cursor goes. */
const SLASH: [id: string, text: string, words?: string][] = [
  ["h1", "# ${}"], ["h2", "## ${}"], ["h3", "### ${}"],
  ["bullets", "- ${}"], ["numbers", "1. ${}"], ["tasks", "- [ ] ${}", "todo checkbox"], ["quote", "> ${}"], ["callout", "> [!${note}] ${}\n> ", "note warning"],
  ["table", "| ${1} | ${2} |\n| --- | --- |\n| ${3} | ${4} |\n\n"], ["code", "```${}\n${}\n```"], ["shell", "```bash\n${}\n```", "bash sh run"], ["sql", "```sql\n${}\n```", "query database"],
  ["math", "$$\n${}\n$$", "latex"], ["mermaid", "```mermaid\nflowchart LR\n\tA[${}] --> B\n```", "diagram"], ["base", "```base\nviews:\n  - type: table\n    name: ${}\n```"], ["query", "```query\n${}\n```", "search"],
  ["divider", "---\n${}", "hr"], ["link", "[[${}"], ["footnote", "^[${}]"],
];
export interface SlashHooks {
  template: () => void;
  properties: () => void;
}
const slash =
  (hooks: SlashHooks) =>
  (context: CompletionContext): CompletionResult | null => {
    const m = context.matchBefore(/(?:^|\s)\/[\p{L}\p{N}]*$/u);
    if (!m) return null;
    const from = m.from + m.text.indexOf("/");
    const option = (id: string, words: string, run: (view: EditorView, c: Completion, a: number, b: number) => void, boost = 0): Completion => ({ label: `/${t(`notes.editor.slash.${id}`)}`, detail: words || undefined, type: "command", boost, apply: run });
    const text = (value: () => string) => (view: EditorView, c: Completion, a: number, b: number) => {
      const insert = value();
      view.dispatch({ changes: { from: a, to: b, insert }, selection: { anchor: a + insert.length }, annotations: pickedCompletion.of(c), userEvent: "input.complete" });
    };
    const action = (run: () => void) => (view: EditorView, c: Completion, a: number, b: number) => {
      view.dispatch({ changes: { from: a, to: b }, annotations: pickedCompletion.of(c), userEvent: "delete" });
      run();
    };
    return {
      from,
      validFor: /^\/[\p{L}\p{N}]*$/u,
      options: [
        ...SLASH.map(([id, body, words], i) => option(id, words ?? "", snippet(body), -i / 10)),
        option("date", "", text(() => formatMoment(new Date(), "YYYY-MM-DD"))),
        option("time", "", text(() => formatMoment(new Date(), "HH:mm"))),
        option("template", "", action(hooks.template)),
        option("properties", "", action(hooks.properties)),
      ],
    };
  };

const outsideCode =
  (source: (c: CompletionContext) => CompletionResult | null | Promise<CompletionResult | null>) =>
  (context: CompletionContext) =>
    ancestor(context.state, context.pos, LITERAL) ? null : source(context);

export const completions = (hooks: SlashHooks): Extension =>
  autocompletion({ override: [links, tagNames, entities, slash(hooks)].map(outsideCode), icons: false, maxRenderedOptions: 60 });

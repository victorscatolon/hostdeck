/** Editing commands of the notes. */
import { indentLess, indentMore } from "@codemirror/commands";
import { syntaxTree } from "@codemirror/language";
import { EditorSelection, type ChangeSpec, type EditorState, type StateCommand } from "@codemirror/state";
import type { EditorView, KeyBinding } from "@codemirror/view";
import type { SyntaxNode } from "@lezer/common";
import { classifyUrl, type LinkTarget } from "../links";
import { liveHost } from "./host";

export function ancestor(state: EditorState, at: number, names: RegExp): SyntaxNode | null {
  for (const side of [-1, 1] as const) {
    for (let n: SyntaxNode | null = syntaxTree(state).resolveInner(at, side); n; n = n.parent) if (names.test(n.name)) return n;
  }
  return null;
}

/** Puts a mark around the selection or the word, or takes it off. */
export const toggleMark =
  (mark: string): StateCommand =>
  ({ state, dispatch }) => {
    const size = mark.length;
    const change = state.changeByRange((range) => {
      const word = range.empty ? state.wordAt(range.head) : null;
      let { from, to } = word ?? range;
      // Spaces at the ends would stop the marks from working.
      const text = state.sliceDoc(from, to);
      if (text.trim()) {
        from += text.length - text.trimStart().length;
        to -= text.length - text.trimEnd().length;
      }
      const run = (at: number, step: -1 | 1) => {
        let n = 0;
        while (state.sliceDoc(step < 0 ? at - n - 1 : at + n, step < 0 ? at - n : at + n + 1) === mark[0]) n++;
        return n;
      };
      // `**` around does not mean there is an italic mark to take off, nor the opposite.
      const has = (n: number) => (mark === "*" ? n % 2 === 1 : n >= size);
      const outside = has(run(from, -1)) && has(run(to, 1));
      const inner = state.sliceDoc(from, to);
      const inside = !outside && inner.length >= size * 2 && inner.startsWith(mark) && inner.endsWith(mark) && (mark !== "*" || !inner.startsWith("**") || inner.startsWith("***"));
      if (outside) {
        const at = (n: number) => n - size;
        return { changes: [{ from: from - size, to: from }, { from: to, to: to + size }], range: range.empty ? EditorSelection.cursor(at(range.head)) : EditorSelection.range(at(from), at(to)) };
      }
      if (inside) return { changes: [{ from, to: from + size }, { from: to - size, to }], range: EditorSelection.range(from, to - size * 2) };
      return { changes: [{ from, insert: mark }, { from: to, insert: mark }], range: range.empty ? EditorSelection.cursor(range.head + size) : EditorSelection.range(from + size, to + size) };
    });
    dispatch(state.update(change, { userEvent: "input", scrollIntoView: true }));
    return true;
  };

/** `[text](|)`, or `[|](address)` when the selection is an address. */
export const insertLink: StateCommand = ({ state, dispatch }) => {
  const change = state.changeByRange((range) => {
    const { from, to } = range.empty ? (state.wordAt(range.head) ?? range) : range;
    const text = state.sliceDoc(from, to);
    const isUrl = /^(https?:\/\/|mailto:)\S+$/i.test(text);
    const insert = isUrl ? `[](${text})` : `[${text}]()`;
    return { changes: { from, to, insert }, range: EditorSelection.cursor(isUrl || !text ? from + 1 : from + insert.length - 1) };
  });
  dispatch(state.update(change, { userEvent: "input", scrollIntoView: true }));
  return true;
};

const ITEM = /^([\s>]*)([-*+]|\d+[.)])( +)(?:\[(.)\] )?/;
/** Marks or unmarks the tasks of the selection; what is not a task becomes one. */
export const toggleTasks: StateCommand = ({ state, dispatch }) => {
  const changes: ChangeSpec[] = [];
  const seen = new Set<number>();
  for (const r of state.selection.ranges) {
    for (let n = state.doc.lineAt(r.from).number; n <= state.doc.lineAt(r.to).number; n++) {
      if (seen.has(n)) continue;
      seen.add(n);
      const line = state.doc.line(n);
      const m = ITEM.exec(line.text) as (string | undefined)[] | null;
      if (m?.[4] !== undefined) {
        const at = line.from + m[0]!.length - 3;
        changes.push({ from: at, to: at + 1, insert: m[4] === " " ? "x" : " " });
      } else if (m) changes.push({ from: line.from + m[0]!.length, insert: "[ ] " });
      else if (line.text.trim() || r.empty) changes.push({ from: line.from + /^[\s>]*/.exec(line.text)![0].length, insert: "- [ ] " });
    }
  }
  dispatch(state.update({ changes, userEvent: "input" }));
  return true;
};

/** In a list, Tab moves the whole item; in a table, it goes to the next cell. */
const tab =
  (back: boolean): StateCommand =>
  (target) => {
    const { state, dispatch } = target;
    const { main } = state.selection;
    const line = state.doc.lineAt(main.head);
    if (main.empty && ancestor(state, main.head, /^Table$/)) {
      const bars: number[] = [];
      for (let l = line.number + (back ? -1 : 0); l <= line.number + (back ? 0 : 1); l++) {
        if (l < 1 || l > state.doc.lines) continue;
        const { from, text } = state.doc.line(l);
        for (const m of text.matchAll(/(?<!\\)\|(?=.*\S)/g)) bars.push(from + m.index + 1);
      }
      const own = bars.findLast((b) => b <= main.head) ?? line.from;
      const next = back ? bars.findLast((b) => b < own) : bars.find((b) => b > main.head);
      if (next !== undefined) {
        const at = next + /^ ?/.exec(state.sliceDoc(next, next + 1))![0].length;
        dispatch(state.update({ selection: { anchor: at }, scrollIntoView: true, userEvent: "select" }));
        return true;
      }
    }
    if (back) return indentLess(target);
    if (!main.empty || ITEM.test(line.text)) return indentMore(target);
    dispatch(state.update(state.replaceSelection("\t"), { userEvent: "input", scrollIntoView: true }));
    return true;
  };

/** The link at a position of the text. */
export function linkAt(state: EditorState, at: number): LinkTarget | null {
  const n = ancestor(state, at, /^(WikiLink|WikiEmbed|Link|Image|Autolink|URL)$/);
  if (!n) return null;
  if (n.name.startsWith("Wiki")) {
    const target = n.getChild("WikiTarget")!;
    return { type: "note", target: state.sliceDoc(target.from, target.to).trim() };
  }
  const holder = n.name === "URL" && /^(Link|Image)$/.test(n.parent?.name ?? "") ? n.parent! : n;
  const url = holder.name === "URL" ? holder : holder.getChild("URL");
  return url ? classifyUrl(state.sliceDoc(url.from, url.to)) : null;
}
const follow = (beside: boolean) => (view: EditorView) => {
  const link = linkAt(view.state, view.state.selection.main.head);
  if (link) view.state.facet(liveHost).follow(link, beside);
  return !!link;
};
const preview = (view: EditorView) => {
  const { head } = view.state.selection.main;
  const link = linkAt(view.state, head);
  const at = view.coordsAtPos(head);
  if (link?.type !== "note" || !at) return false;
  view.state.facet(liveHost).preview(link.target, new DOMRect(at.left, at.top, 0, at.bottom - at.top));
  return true;
};

export const noteKeys: KeyBinding[] = [
  { key: "Mod-b", run: toggleMark("**"), preventDefault: true },
  { key: "Mod-i", run: toggleMark("*"), preventDefault: true },
  { key: "Mod-e", run: toggleMark("`"), preventDefault: true },
  { key: "Mod-k", run: insertLink, preventDefault: true },
  { key: "Mod-Enter", run: toggleTasks },
  { key: "Alt-Enter", run: follow(false) },
  { key: "Mod-Alt-Enter", run: follow(true) },
  { key: "Alt-Shift-Enter", run: preview },
  { key: "Tab", run: tab(false), shift: tab(true) },
];

/**
 * Blocks drawn in place of their source: properties, tables, formulas, diagrams, bases and searches.
 * They change the height of the text, so they cannot depend on what is visible: they live in a
 * state field. A key only looks at what is near it, and the rest follows shortly after.
 */
import { syntaxTree } from "@codemirror/language";
import { EditorSelection, EditorState, StateEffect, StateField, type Extension, type Range, type Transaction } from "@codemirror/state";
import { Decoration, EditorView, ViewPlugin, type DecorationSet, type ViewUpdate } from "@codemirror/view";
import { IterMode } from "@lezer/common";
import type { Component } from "vue";
import LiveBlock from "@/components/notes/editor/LiveBlock.vue";
import LiveTable from "@/components/notes/editor/LiveTable.vue";
import PropertiesEditor from "@/components/notes/editor/PropertiesEditor.vue";
import { isDrawn } from "../blocks";
import { innerYaml, Properties, wrapYaml } from "../properties";
import { codeText } from "../render";
import { isUsed, showYaml, touches, yamlShown } from "./host";
import { VueWidget } from "./widget";

const rescan = StateEffect.define();
/** How far after an edit the blocks are looked at again at once. */
const NEAR = 10_000;

const select = (view: EditorView, at: number) => {
  view.focus();
  view.dispatch({ selection: { anchor: Math.min(at, view.state.doc.length) }, scrollIntoView: true, userEvent: "select" });
};
export function editProperties(view: EditorView, change: (p: Properties) => void) {
  const end = propertiesEnd(view.state);
  const parsed = Properties.parse(end < 0 ? "" : innerYaml(view.state.sliceDoc(0, end)));
  if (!parsed) return;
  change(parsed);
  const yaml = parsed.toString();
  const bom = view.state.sliceDoc(0, 1) === "\ufeff" ? "\ufeff" : "";
  const insert = yaml ? bom + wrapYaml(yaml) : "";
  if (end < 0) {
    if (insert) view.dispatch({ changes: { from: 0, insert: `${insert}\n` }, userEvent: "input.properties" });
    return;
  }
  const to = insert ? end : Math.min(end + 1, view.state.doc.length);
  view.dispatch({ changes: { from: 0, to, insert }, userEvent: "input.properties" });
}
/** End of the properties, or -1. */
export function propertiesEnd(state: EditorState): number {
  const first = syntaxTree(state).topNode.firstChild;
  return first?.name === "Frontmatter" ? first.to : -1;
}

function properties(state: EditorState, to: number): Range<Decoration> | null {
  const source = state.sliceDoc(0, to);
  const valid = Properties.parse(innerYaml(source)) !== null;
  const asText = !valid || (state.field(yamlShown, false) ?? false);
  const widget = new VueWidget({
    component: PropertiesEditor as Component,
    props: { source, valid, asText },
    block: true,
    actions: (view) => ({
      onEdit: (change: (p: Properties) => void) => editProperties(view, change),
      onSource: (on: boolean) => {
        view.dispatch({ effects: showYaml.of(on) });
        if (on) select(view, Math.min(4, view.state.doc.length));
      },
      onLeave: () => select(view, propertiesEnd(view.state) + 1),
    }),
  });
  if (asText) return Decoration.widget({ widget, block: true, side: -1 }).range(0);
  return Decoration.replace({ widget, block: true, properties: true }).range(0, to);
}

function scan(state: EditorState, from: number, to: number): Range<Decoration>[] {
  const out: Range<Decoration>[] = [];
  const replace = (start: number, end: number, widget: VueWidget) => out.push(Decoration.replace({ widget, block: true }).range(start, end));
  syntaxTree(state).iterate({
    from,
    to,
    mode: IterMode.IgnoreMounts,
    enter(n) {
      if (n.type.isAnonymous || n.name === "Document") return true;
      if (n.name === "Frontmatter") {
        const deco = properties(state, n.to);
        if (deco) out.push(deco);
        return false;
      }
      const table = n.name === "Table";
      if (!table && n.name !== "BlockMath" && n.name !== "FencedCode") return false;
      const start = state.doc.lineAt(n.from).from;
      const end = state.doc.lineAt(n.to).to;
      if (touches(state, start, end)) return false;
      if (table) {
        const source = state.sliceDoc(start, end);
        // Bigger than this, the source is faster to work with than a table with thousands of cells.
        if (source.length < 60_000) replace(start, end, new VueWidget({ component: LiveTable as Component, props: { source }, block: true, actions: (view, dom) => ({ onEdit: (at: number) => select(view, view.posAtDOM(dom) + at) }) }));
        return false;
      }
      const node = n.node;
      const info = node.getChild("CodeInfo");
      const lang = n.name === "BlockMath" ? "math" : info ? state.sliceDoc(info.from, info.to) : "";
      if (!isDrawn(lang)) return false;
      const marks = node.getChildren("MathMark");
      const doc = { slice: (a: number, b: number) => state.sliceDoc(a, b) };
      const code = n.name === "BlockMath" ? state.sliceDoc(marks[0].to, marks.length > 1 ? marks[1].from : n.to) : codeText(node, doc);
      const inside = n.name === "BlockMath" ? 2 : Math.min(end, state.doc.lineAt(n.from).to + 1) - start;
      replace(start, end, new VueWidget({ component: LiveBlock as Component, props: { info: lang, code }, block: true, height: 60, actions: (view, dom) => ({ onEdit: () => select(view, view.posAtDOM(dom) + inside) }) }));
      return false;
    },
  });
  return out;
}

/** Looks again at the lines between two positions. */
function patch(deco: DecorationSet, state: EditorState, from: number, to: number): DecorationSet {
  const a = state.doc.lineAt(Math.min(from, state.doc.length)).from;
  const b = state.doc.lineAt(Math.min(to, state.doc.length)).to;
  const add = scan(state, a, b);
  let start = a;
  let end = b;
  for (const r of add) {
    start = Math.min(start, r.from);
    end = Math.max(end, r.to);
  }
  const near = (x: number, y: number) => (x <= b && y >= a) || add.some((r) => r.from <= y && r.to >= x);
  return deco.update({ filterFrom: start, filterTo: end, filter: (x, y) => !near(x, y), add, sort: true });
}
/** The range of the form of properties, if it is on the screen. */
function formRange(state: EditorState): DecorationSet {
  const first = state.field(field, false)?.iter();
  return first?.value && (first.value.spec as { properties?: boolean }).properties ? Decoration.set(first.value.range(first.from, first.to)) : Decoration.none;
}
const field = StateField.define<DecorationSet>({
  create: (state) => Decoration.set(scan(state, 0, state.doc.length), true),
  update(deco, tr) {
    const { state } = tr;
    const yaml = tr.effects.some((e) => e.is(showYaml));
    const used = isUsed(state) !== isUsed(tr.startState);
    if (tr.effects.some((e) => e.is(rescan)) || used || (!tr.docChanged && syntaxTree(state) !== syntaxTree(tr.startState))) return Decoration.set(scan(state, 0, state.doc.length), true);
    let next = deco;
    if (tr.docChanged) {
      next = deco.map(tr.changes);
      tr.changes.iterChangedRanges((_, __, from, to) => {
        next = patch(next, state, from, to + NEAR);
      });
    }
    if (yaml) next = patch(next, state, 0, 0);
    if (tr.selection || tr.docChanged) {
      for (const r of tr.startState.selection.ranges) next = patch(next, state, tr.changes.mapPos(r.from), tr.changes.mapPos(r.to));
      for (const r of state.selection.ranges) next = patch(next, state, r.from, r.to);
    }
    return next;
  },
  provide: (f) => [EditorView.decorations.from(f), EditorView.atomicRanges.of((view) => formRange(view.state))],
});

/** Blocks far from an edit: a fence that was opened or closed changes everything after it. */
const follow = ViewPlugin.fromClass(
  class {
    private timer: ReturnType<typeof setTimeout> | undefined;
    update(u: ViewUpdate) {
      if (!u.docChanged) return;
      clearTimeout(this.timer);
      this.timer = setTimeout(() => u.view.dispatch({ effects: rescan.of(null) }), 400);
    }
    destroy() {
      clearTimeout(this.timer);
    }
  },
);

/** With the form on the screen, the cursor stays after the properties and what is typed never joins them. */
const guard = EditorState.transactionFilter.of((tr: Transaction) => {
  const { startState } = tr;
  if (!formRange(startState).size) return tr;
  const end = propertiesEnd(startState);
  if (tr.docChanged && end === startState.doc.length) {
    let joins = false;
    tr.changes.iterChanges((from) => (joins ||= from === end));
    // Without a line break after them, the text would go in the closing line.
    if (joins && tr.changes.apply(startState.doc).sliceString(end, end + 1) !== "\n") return [{ changes: { from: end, insert: "\n" } }, tr];
  }
  if (tr.docChanged || !tr.selection) return tr;
  const { main } = tr.selection;
  if (!main.empty || main.head > end || tr.selection.ranges.length > 1) return tr;
  return [tr, { selection: EditorSelection.cursor(Math.min(end + 1, startState.doc.length)) }];
});

export const liveBlocks: Extension = [yamlShown, field, follow, guard];

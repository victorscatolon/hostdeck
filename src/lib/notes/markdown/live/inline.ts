/** Live preview inside the lines: hides the marks and draws the rest, only in what is visible. */
import { codeFolding, foldable, foldedRanges, foldEffect, syntaxTree, unfoldEffect } from "@codemirror/language";
import type { EditorState, Extension, Range } from "@codemirror/state";
import { Decoration, EditorView, ViewPlugin, WidgetType, type DecorationSet, type ViewUpdate } from "@codemirror/view";
import { IterMode, type SyntaxNode } from "@lezer/common";
import type { Component } from "vue";
import CalloutMark from "@/components/notes/editor/CalloutMark.vue";
import CodeTools from "@/components/notes/editor/CodeTools.vue";
import EntityChip from "@/components/notes/editor/EntityChip.vue";
import LiveEmbed from "@/components/notes/editor/LiveEmbed.vue";
import LiveRemoteImage from "@/components/notes/editor/LiveRemoteImage.vue";
import MathView from "@/components/notes/editor/MathView.vue";
import { t } from "@/i18n";
import { isDrawn } from "../blocks";
import { calloutOf, calloutStyle } from "../callouts";
import { fenceLanguage } from "../languages";
import { classifyUrl, imageSize } from "../links";
import { codeText } from "../render";
import { headingLevel } from "../scan";
import { linksChanged, liveHost, touches } from "./host";
import { VueWidget } from "./widget";

const hide = Decoration.replace({});
const marks = new Map<string, Decoration>();
const mark = (cls: string) => marks.get(cls) ?? marks.set(cls, Decoration.mark({ class: cls })).get(cls)!;
const lines = new Map<string, Decoration>();
const line = (cls: string) => lines.get(cls) ?? lines.set(cls, Decoration.line({ class: cls })).get(cls)!;
const INLINE: Record<string, string> = { Emphasis: "md-em", StrongEmphasis: "md-strong", Strikethrough: "md-strike", Highlight: "md-highlight", InlineCode: "md-inline-code" };

class Bullet extends WidgetType {
  override eq() {
    return true;
  }
  override toDOM() {
    const el = document.createElement("span");
    el.className = "md-bullet";
    el.textContent = "\u2022";
    return el;
  }
  override ignoreEvent() {
    return false;
  }
}
class Rule extends WidgetType {
  override eq() {
    return true;
  }
  override toDOM() {
    const el = document.createElement("span");
    el.className = "md-rule";
    return el;
  }
  override ignoreEvent() {
    return false;
  }
}
/** Changes the state of the task whose marker starts at `at`. */
export function setTask(view: EditorView, at: number, done: boolean) {
  if (!/^\[.\]$/.test(view.state.sliceDoc(at, at + 3))) return;
  view.dispatch({ changes: { from: at + 1, to: at + 2, insert: done ? "x" : " " }, userEvent: "input.task" });
}
class Box extends WidgetType {
  constructor(private readonly done: boolean) {
    super();
  }
  override eq(other: Box) {
    return other.done === this.done;
  }
  override toDOM(view: EditorView) {
    const el = document.createElement("input");
    el.type = "checkbox";
    el.className = "md-check";
    el.checked = this.done;
    el.setAttribute("aria-label", t("notes.editor.toggleTask"));
    el.addEventListener("mousedown", (e) => e.stopPropagation());
    el.addEventListener("change", () => setTask(view, view.posAtDOM(el), el.checked));
    return el;
  }
  override ignoreEvent() {
    return true;
  }
}
const bullet = Decoration.replace({ widget: new Bullet() });
const rule = Decoration.replace({ widget: new Rule() });

/** Hanging indent: the lines a long item wraps to start under its text. */
function hanging(indent: number, marker: number) {
  const width = `calc(${indent} * 0.6em + ${marker}em)`;
  return Decoration.line({ class: "md-item", attributes: { style: `padding-left:${width};text-indent:calc(-1 * ${width})` } });
}

function build(view: EditorView): DecorationSet {
  const { state } = view;
  const { doc } = state;
  const text = { slice: (a: number, b: number) => state.sliceDoc(a, b) };
  const host = state.facet(liveHost);
  const out: Range<Decoration>[] = [];
  const done = new Set<number>();
  const add = (deco: Decoration, from: number, to: number) => {
    if (to > from) out.push(deco.range(from, to));
  };
  const addLine = (deco: Decoration, at: number) => out.push(deco.range(at));
  /** Hides a mark and the space after it. */
  const hideWithSpace = (from: number, to: number) => add(hide, from, state.sliceDoc(to, to + 1) === " " ? to + 1 : to);
  const eachLine = (from: number, to: number, range: { from: number; to: number }, run: (at: number, first: boolean, last: boolean) => void) => {
    const first = doc.lineAt(from).from;
    const last = doc.lineAt(to).from;
    for (let l = doc.lineAt(Math.max(from, range.from)); ; l = doc.line(l.number + 1)) {
      run(l.from, l.from === first, l.from === last);
      if (l.to >= Math.min(to, range.to) || l.number === doc.lines) break;
    }
  };
  const linkClass = (target: string) => (host.context.links.get(target) === null ? "md-link md-unresolved" : "md-link");

  function image(n: SyntaxNode, target: string, label: string, alt: string) {
    const widget = new VueWidget({ component: LiveEmbed as Component, props: { target, label, alt }, className: "md-inline-widget", height: 24, actions: (v, dom) => ({ onEdit: () => (v.focus(), v.dispatch({ selection: { anchor: v.posAtDOM(dom) + 2 }, userEvent: "select" })) }) });
    if (touches(state, n.from, n.to)) out.push(Decoration.widget({ widget, side: 1 }).range(n.to));
    else add(Decoration.replace({ widget }), n.from, n.to);
  }
  function link(n: SyntaxNode, open: boolean) {
    const [first, close] = n.getChildren("LinkMark") as (SyntaxNode | undefined)[];
    const url = n.getChild("URL");
    if (!first || !close || !url) return;
    const target = classifyUrl(state.sliceDoc(url.from, url.to));
    if (n.name === "Image") {
      const parts = state.sliceDoc(first.to, close.from).split("|");
      const size = imageSize(parts.at(-1)!);
      const alt = (size ? parts.slice(0, -1) : parts).join("|");
      if (target.type === "note") image(n, target.target, size ? parts.at(-1)!.trim() : "", alt);
      else if (!open) add(Decoration.replace({ widget: new VueWidget({ component: LiveRemoteImage as Component, props: { url: state.sliceDoc(url.from, url.to), alt }, className: "md-inline-widget" }) }), n.from, n.to);
      return;
    }
    if (target.type === "entity" && !open) {
      const name = state.sliceDoc(first.to, close.from);
      return add(Decoration.replace({ widget: new VueWidget({ component: EntityChip as Component, props: { kind: target.kind, id: target.id, name } }) }), n.from, n.to);
    }
    const cls = target.type === "note" ? linkClass(target.target) : target.type === "external" ? "md-link md-external" : target.type === "blocked" ? "md-blocked" : "md-link";
    const attributes: Record<string, string> = { "data-link": state.sliceDoc(url.from, url.to), title: target.type === "note" ? target.target : state.sliceDoc(url.from, url.to) };
    if (target.type === "note") attributes["data-target"] = target.target;
    const empty = close.from === first.to;
    add(Decoration.mark({ class: cls, attributes }), empty ? n.from : first.to, empty ? n.to : close.from);
    if (!open && !empty) {
      add(hide, first.from, first.to);
      add(hide, close.from, n.to);
    }
  }

  for (const range of view.visibleRanges) {
    syntaxTree(state).iterate({
      from: range.from,
      to: range.to,
      mode: IterMode.IgnoreMounts,
      enter(ref) {
        if (ref.type.isAnonymous) return true;
        const { name, from, to } = ref;
        const level = headingLevel(name);
        if (level) {
          eachLine(from, to, range, (at) => addLine(line(`md-h${level}`), at));
          return true;
        }
        const cls = INLINE[name] as string | undefined;
        if (cls) {
          add(mark(cls), from, to);
          return true;
        }
        switch (name) {
          case "HeaderMark": {
            const l = doc.lineAt(from);
            // The line under a title stays: without it there would be an empty line.
            if (/^[=-]/.test(state.sliceDoc(from, from + 1))) add(mark("md-mark"), from, to);
            else if (touches(state, l.from, l.to)) add(mark("md-mark"), from, to);
            else if (from - l.from < 4) hideWithSpace(from, to);
            else add(hide, from, to);
            return false;
          }
          case "EmphasisMark":
          case "StrikethroughMark":
          case "HighlightMark":
          case "CodeMark": {
            const parent = ref.node.parent!;
            if (parent.name === "FencedCode") return false;
            add(touches(state, parent.from, parent.to) ? mark("md-mark") : hide, from, to);
            return false;
          }
          case "Escape":
            if (!touches(state, from, to)) add(hide, from, from + 1);
            return false;
          case "WikiLink": {
            const node = ref.node;
            const target = state.sliceDoc(node.getChild("WikiTarget")!.from, node.getChild("WikiTarget")!.to).trim();
            const shown = node.getChild("WikiAlias") ?? node.getChild("WikiTarget")!;
            add(Decoration.mark({ class: linkClass(target), attributes: { "data-target": target, title: target } }), shown.from, shown.to);
            const open = touches(state, from, to);
            if (shown.from === shown.to) return false;
            add(open ? mark("md-mark") : hide, from, shown.from);
            add(open ? mark("md-mark") : hide, shown.to, to);
            return false;
          }
          case "WikiEmbed": {
            const target = ref.node.getChild("WikiTarget")!;
            const alias = ref.node.getChild("WikiAlias");
            image(ref.node, state.sliceDoc(target.from, target.to).trim(), alias ? state.sliceDoc(alias.from, alias.to).trim() : "", "");
            return false;
          }
          case "Link":
          case "Image":
            link(ref.node, touches(state, from, to));
            return name === "Link";
          case "Autolink":
          case "URL": {
            if (ref.node.parent?.name === "Link" || ref.node.parent?.name === "LinkReference") return false;
            const url = state.sliceDoc(from, to).replace(/^<|>$/g, "");
            add(Decoration.mark({ class: "md-link md-external", attributes: { "data-link": url, title: url } }), from, to);
            return false;
          }
          case "LinkMark":
          case "LinkTitle":
          case "LinkLabel":
          case "HTMLTag":
          case "HTMLBlock":
          case "Comment":
          case "CommentBlock":
          case "FootnoteMark":
          case "BlockId":
          case "InlineFootnote":
            add(mark("md-mark"), from, to);
            return name === "InlineFootnote";
          case "NoteComment":
          case "NoteCommentBlock":
            add(mark("md-comment"), from, to);
            return false;
          case "NoteTag":
            add(Decoration.mark({ class: "md-tag", attributes: { "data-tag": state.sliceDoc(from + 1, to) } }), from, to);
            return false;
          case "FootnoteRef":
            add(mark("md-footnote-live"), from, to);
            return false;
          case "InlineMath": {
            const [open, close] = ref.node.getChildren("MathMark");
            if (touches(state, from, to) || state.sliceDoc(from, to).includes("\n")) add(mark("md-inline-code"), from, to);
            else add(Decoration.replace({ widget: new VueWidget({ component: MathView as Component, props: { tex: state.sliceDoc(open.to, close.from), display: open.to - open.from === 2 }, passive: true }) }), from, to);
            return false;
          }
          case "HorizontalRule":
            if (!touches(state, from, to)) add(rule, from, to);
            return false;
          case "ListItem": {
            const l = doc.lineAt(from);
            const listMark = ref.node.firstChild;
            if (listMark?.name === "ListMark" && !done.has(l.from) && listMark.from >= range.from - l.length) {
              done.add(l.from);
              const lead = /^[\s>]*/.exec(l.text)![0].replace(/>/g, "");
              let columns = 0;
              for (const ch of lead) columns += ch === "\t" ? 4 - (columns % 4) : 1;
              addLine(hanging(columns, 1.4), l.from);
              // A tab would stop at a column of its own, because of the negative indent.
              if (lead) add(Decoration.mark({ class: "md-indent", attributes: { style: `width:${columns * 0.6}em` } }), l.from + l.text.indexOf(lead), listMark.from);
            }
            return true;
          }
          case "ListMark": {
            const after = state.sliceDoc(to, to + 1) === " " ? to + 1 : to;
            const parent = ref.node.parent!;
            const task = parent.getChild("Task")?.getChild("TaskMarker");
            if (touches(state, from, to) || after === to) add(mark("md-list-mark"), from, after);
            else if (task && !touches(state, task.from, task.to)) add(hide, from, after);
            else if (parent.parent?.name === "OrderedList") add(mark("md-list-mark"), from, after);
            else add(bullet, from, after);
            return false;
          }
          case "TaskMarker": {
            const done1 = state.sliceDoc(from + 1, from + 2) !== " ";
            if (!touches(state, from, to)) add(Decoration.replace({ widget: new Box(done1) }), from, state.sliceDoc(to, to + 1) === " " ? to + 1 : to);
            if (done1) add(mark("md-task-done"), to, ref.node.parent!.to);
            return false;
          }
          case "Blockquote": {
            const callout = calloutOf(ref.node, text);
            if (!callout) {
              eachLine(from, to, range, (at) => addLine(line("md-quote"), at));
              return true;
            }
            const { tone } = calloutStyle(callout.type);
            eachLine(from, to, range, (at, first, last) => addLine(Decoration.line({ class: `md-callout-line${first ? " md-callout-first" : ""}${last ? " md-callout-last" : ""}`, attributes: { "data-tone": tone } }), at));
            return true;
          }
          case "CalloutMark": {
            const quote = ref.node.parent?.parent;
            const callout = quote?.name === "Blockquote" ? calloutOf(quote, text) : null;
            if (!callout) return false;
            const l = doc.lineAt(from);
            const titled = state.sliceDoc(callout.title.from, callout.title.to).trim() !== "";
            if (touches(state, l.from, l.to)) {
              add(mark("md-mark"), from, to);
              return false;
            }
            const fold = foldable(state, l.from, l.to);
            let folded = false;
            if (fold) foldedRanges(state).between(fold.from, fold.to, (a, b) => void (folded ||= a === fold.from && b === fold.to));
            const widget = new VueWidget({
              component: CalloutMark as Component,
              props: { type: callout.type, label: titled ? "" : callout.label, fold: callout.fold !== "" && !!fold, folded },
              actions: (v) => ({ onToggle: () => fold && v.dispatch({ effects: (folded ? unfoldEffect : foldEffect).of(fold) }) }),
            });
            add(Decoration.replace({ widget }), from, to);
            return false;
          }
          case "QuoteMark": {
            const l = doc.lineAt(from);
            if (touches(state, l.from, l.to)) add(mark("md-mark"), from, to);
            else hideWithSpace(from, to);
            return false;
          }
          case "FencedCode": {
            const node = ref.node;
            const info = node.getChild("CodeInfo");
            const lang = info ? state.sliceDoc(info.from, info.to) : "";
            const open = touches(state, from, to);
            if (isDrawn(lang) && !open && node.parent?.name === "Document") return false;
            const fences = node.getChildren("CodeMark");
            eachLine(from, to, range, (at, first, last) => {
              addLine(line(`md-codeline${first ? " md-code-first" : ""}${last ? " md-code-last" : ""}`), at);
            });
            for (const f of fences) add(open ? mark("md-mark") : hide, f.from, f.to);
            if (info) add(open ? mark("md-mark") : hide, info.from, info.to);
            const first = doc.lineAt(from);
            if (first.from >= range.from) {
              const code = codeText(node, text);
              // The code itself stays out of the identity of the widget: it changes on every key.
              out.push(Decoration.widget({ widget: new VueWidget({ component: CodeTools as Component, props: { info: fenceLanguage(lang) }, className: "md-code-live", actions: (v, dom) => ({ code: () => currentCode(v, dom, code) }) }), side: 1 }).range(first.to));
            }
            return false;
          }
          case "CodeBlock":
            eachLine(from, to, range, (at) => addLine(line("md-codeline"), at));
            return false;
          case "BlockMath":
          case "Table":
          case "Frontmatter":
            if (touches(state, from, to) || name === "Frontmatter") eachLine(from, to, range, (at) => addLine(line("md-source"), at));
            return false;
          default:
            return true;
        }
      },
    });
  }
  return Decoration.set(out, true);
}
/** Code of the block the widget is in, as it is now. */
function currentCode(view: EditorView, dom: HTMLElement, fallback: string): string {
  const at = view.posAtDOM(dom);
  let node: SyntaxNode | null = syntaxTree(view.state).resolveInner(at, -1);
  while (node && node.name !== "FencedCode") node = node.parent;
  return node ? codeText(node, { slice: (a, b) => view.state.sliceDoc(a, b) }) : fallback;
}

const preview = ViewPlugin.fromClass(
  class {
    decorations: DecorationSet;
    private readonly off: () => void;
    constructor(view: EditorView) {
      this.decorations = build(view);
      this.off = view.state.facet(liveHost).context.links.onUpdate(() => view.dispatch({ effects: linksChanged.of(null) }));
    }
    update(u: ViewUpdate) {
      if (u.docChanged || u.selectionSet || u.viewportChanged || u.focusChanged || syntaxTree(u.startState) !== syntaxTree(u.state) || u.transactions.some((tr) => tr.effects.length)) this.decorations = build(u.view);
    }
    destroy() {
      this.off();
    }
  },
  { decorations: (p) => p.decorations },
);

/** Callouts written with `-` start closed. */
export function foldCallouts(state: EditorState) {
  const effects: ReturnType<typeof foldEffect.of>[] = [];
  const text = { slice: (a: number, b: number) => state.sliceDoc(a, b) };
  syntaxTree(state).iterate({
    enter(n) {
      if (n.name !== "Blockquote") return n.type.isAnonymous || n.name === "Document";
      if (calloutOf(n.node, text)?.fold === "-") {
        const l = state.doc.lineAt(n.from);
        const range = foldable(state, l.from, l.to);
        if (range) effects.push(foldEffect.of(range));
      }
      return false;
    },
  });
  return effects;
}
export const liveInline: Extension = [preview, codeFolding()];

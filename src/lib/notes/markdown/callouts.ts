import { Bug, Check, CircleAlert, CircleHelp, ClipboardList, Flame, Info, List, ListTodo, Pencil, Quote, X, Zap } from "@lucide/vue";
import type { SyntaxNode } from "@lezer/common";
import type { Component } from "vue";

export interface CalloutStyle {
  icon: Component;
  /** Token of the colour; see `md-callout` in markdown.css. */
  tone: "accent" | "blue" | "cyan" | "green" | "olive" | "pink" | "danger" | "prod" | "slate";
}
const STYLES: [names: string, style: CalloutStyle][] = [
  ["note", { icon: Pencil, tone: "blue" }],
  ["abstract summary tldr", { icon: ClipboardList, tone: "cyan" }],
  ["info", { icon: Info, tone: "blue" }],
  ["todo", { icon: ListTodo, tone: "blue" }],
  ["tip hint important", { icon: Flame, tone: "accent" }],
  ["success check done", { icon: Check, tone: "green" }],
  ["question help faq", { icon: CircleHelp, tone: "olive" }],
  ["warning caution attention", { icon: CircleAlert, tone: "prod" }],
  ["failure fail missing", { icon: X, tone: "danger" }],
  ["danger error", { icon: Zap, tone: "danger" }],
  ["bug", { icon: Bug, tone: "danger" }],
  ["example", { icon: List, tone: "pink" }],
  ["quote cite", { icon: Quote, tone: "slate" }],
];
export const CALLOUT_TYPES = STYLES.map(([names]) => names.split(" ")[0]);
const byName = new Map(STYLES.flatMap(([names, style]) => names.split(" ").map((n) => [n, style] as const)));
/** An unknown type looks like a note, as in Obsidian. */
export const calloutStyle = (type: string): CalloutStyle => byName.get(type) ?? byName.get("note")!;

export interface Callout {
  type: string;
  /** Shown when there is no title. */
  label: string;
  fold: "" | "+" | "-";
  mark: SyntaxNode;
  /** The title, in the first line of the paragraph. */
  title: { from: number; to: number };
  paragraph: SyntaxNode;
}
/** The callout of a `Blockquote`, if it is one. */
export function calloutOf(quote: SyntaxNode, body: { slice(from: number, to: number): string }): Callout | null {
  const paragraph = quote.getChild("Paragraph");
  const mark = paragraph?.firstChild;
  if (!paragraph || mark?.name !== "CalloutMark" || mark.from !== paragraph.from) return null;
  const before = quote.firstChild;
  if (before?.name !== "QuoteMark" || before.nextSibling?.from !== paragraph.from) return null;
  const m = /^\[!([^\]|]+)(?:\|[^\]]*)?\]([+-]?)$/.exec(body.slice(mark.from, mark.to));
  if (!m) return null;
  const text = body.slice(mark.to, paragraph.to);
  const nl = text.indexOf("\n");
  const type = m[1].trim().toLowerCase();
  const name = m[1].trim();
  return { type, label: name.charAt(0).toUpperCase() + name.slice(1), fold: m[2] as Callout["fold"], mark, title: { from: mark.to, to: nl < 0 ? paragraph.to : mark.to + nl }, paragraph };
}

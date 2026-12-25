/** What a line of JSON shown in the editor is, to copy it from the menu. */
import { ensureSyntaxTree, syntaxTree } from "@codemirror/language";
import type { EditorState } from "@codemirror/state";

type Node = ReturnType<ReturnType<typeof syntaxTree>["resolveInner"]>;
export interface JsonItem {
  /** `null` in an item of a list and at the root. */
  key: string | null;
  /** Text without its quotes; objects and lists as JSON. `null` if the text was cut before their end. */
  value: string | null;
  /** As it is written, with the key; only the line when the end is missing. */
  text: string;
}
const VALUES = new Set(["Object", "Array", "String", "Number", "True", "False", "Null"]);
/** How long to read a large document. Without all of it, the end of an object may not be known. */
const TIME = 500;

const plain = (raw: string) => {
  try {
    return String(JSON.parse(raw));
  } catch {
    return raw;
  }
};

/** `null` when the language is not JSON, on an empty line or where it is not valid. */
export function jsonAt(state: EditorState, pos: number): JsonItem | null {
  const line = state.doc.lineAt(pos);
  const start = line.from + (line.text.length - line.text.trimStart().length);
  if (start === line.to) return null;
  const tree = ensureSyntaxTree(state, state.doc.length, TIME) ?? syntaxTree(state);
  if (tree.topNode.name !== "JsonText") return null;
  let node: Node | null = tree.resolveInner(start, 1);
  // A closing line belongs to what it closes; brackets and names, to what they are part of.
  while (node && node.name !== "Property" && !(VALUES.has(node.name) && node.parent?.name !== "Property")) node = node.parent;
  if (!node) return null;
  const property = node.name === "Property" ? node : null;
  const value = property ? property.lastChild : node;
  if (!value || !VALUES.has(value.name)) return null;
  const end = { Object: "}", Array: "]" }[value.name];
  const whole = !end || value.lastChild?.name === end;
  // The lines below the first lose the indentation of where it was.
  const first = state.doc.lineAt(node.from).text;
  const indent = first.slice(0, first.length - first.trimStart().length);
  const cut = (from: number, to: number) => {
    const text = state.sliceDoc(from, to);
    return indent ? text.replaceAll(`\n${indent}`, "\n") : text;
  };
  const raw = whole ? cut(value.from, value.to) : "";
  const name = property?.getChild("PropertyName");
  return {
    key: name ? plain(state.sliceDoc(name.from, name.to)) : null,
    value: !whole ? null : value.name === "String" ? plain(raw) : raw,
    text: whole ? cut(node.from, node.to) : line.text.trim(),
  };
}

/** `{{name}}` in any text: reading, state of each one and completion. */
import type { ApiVisibleVariable } from "@/ipc/bindings/ApiVisibleVariable";

export interface VariableToken {
  from: number;
  to: number;
  name: string;
}
const VARIABLE = /\{\{([^{}]*)\}\}/g;
/** Name of a saved key instead of a variable: `{{vault:name}}`. */
export const VAULT = "vault:";

export function variableTokens(text: string): VariableToken[] {
  return [...text.matchAll(VARIABLE)].flatMap((m) => {
    const name = m[1].trim();
    return name ? [{ from: m.index, to: m.index + m[0].length, name }] : [];
  });
}

export type Piece = { text: string; variable: string | null };
export function variablePieces(text: string): Piece[] {
  const out: Piece[] = [];
  let at = 0;
  for (const v of variableTokens(text)) {
    if (v.from > at) out.push({ text: text.slice(at, v.from), variable: null });
    out.push({ text: text.slice(v.from, v.to), variable: v.name });
    at = v.to;
  }
  if (at < text.length) out.push({ text: text.slice(at), variable: null });
  return out;
}

/** What `{{name}}` stands for. `keys` are the names of the saved keys. */
export function findVariable(name: string, variables: readonly ApiVisibleVariable[], keys: ReadonlySet<string> = new Set()): ApiVisibleVariable | null {
  const found = variables.find((v) => v.key === name);
  if (found) return found;
  if (!name.startsWith(VAULT) || !keys.has(name.slice(VAULT.length).trim())) return null;
  return { key: name, value: "", secret: true, scope: "local", origin: "", local: false, dynamic: false };
}

export interface CompletionSpot {
  /** After the braces. */
  from: number;
  to: number;
  query: string;
  /** The closing braces are already there. */
  closed: boolean;
}
/** Where a variable is being typed, when the cursor is inside `{{`. */
export function variableAt(text: string, cursor: number): CompletionSpot | null {
  const from = text.lastIndexOf("{{", cursor - 1);
  if (from < 0 || from + 2 > cursor) return null;
  const typed = text.slice(from + 2, cursor);
  if (/[{}\n]/.test(typed)) return null;
  const rest = /^[^{}\n]*?(?=\}\})/.exec(text.slice(cursor));
  return { from: from + 2, to: cursor + (rest?.[0].length ?? 0), query: typed.trim(), closed: !!rest };
}
export function insertVariable(text: string, spot: CompletionSpot, name: string): { text: string; cursor: number } {
  const after = text.slice(spot.to);
  return { text: text.slice(0, spot.from) + name + (spot.closed ? "" : "}}") + after, cursor: spot.from + name.length + 2 };
}
export function matchVariables(variables: readonly ApiVisibleVariable[], query: string, limit = 60): ApiVisibleVariable[] {
  const q = query.toLowerCase();
  return variables
    .filter((v) => v.key.toLowerCase().includes(q))
    .sort((a, b) => Number(a.dynamic) - Number(b.dynamic) || Number(b.key.toLowerCase().startsWith(q)) - Number(a.key.toLowerCase().startsWith(q)))
    .slice(0, limit);
}

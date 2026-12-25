/** Completion of `pm` and the older globals, from the list that the script engine itself keeps. */
import type { Completion, CompletionContext, CompletionResult } from "@codemirror/autocomplete";

export interface PmMember {
  path: string;
  kind: "function" | "object" | "property";
  signature?: string;
  doc: string;
  stage?: "test" | "preRequest";
}
export type PmStage = "test" | "preRequest";

/** Members by the object they are in; the globals are in `""`. */
export function groupMembers(list: readonly PmMember[]): Map<string, PmMember[]> {
  const out = new Map<string, PmMember[]>();
  for (const m of list) {
    const dot = m.path.lastIndexOf(".");
    const parent = dot < 0 ? "" : m.path.slice(0, dot);
    out.set(parent, [...(out.get(parent) ?? []), m]);
  }
  return out;
}
export const membersAt = (groups: ReadonlyMap<string, PmMember[]>, parent: string, stage: PmStage) => (groups.get(parent) ?? []).filter((m) => !m.stage || m.stage === stage);

let groups: Promise<Map<string, PmMember[]>> | undefined;
const load = () => (groups ??= import("../../../crates/script/js/api.json").then((m) => groupMembers(m.default as PmMember[])));

export const completePm = (stage: () => PmStage) => async (context: CompletionContext): Promise<CompletionResult | null> => {
  const word = context.matchBefore(/[A-Za-z_$][\w$]*(?:\.[\w$]*)*/);
  if (!word || (word.from === word.to && !context.explicit)) return null;
  const before = context.state.sliceDoc(Math.max(0, word.from - 1), word.from);
  if (before === ".") return null;
  const dot = word.text.lastIndexOf(".");
  const members = membersAt(await load(), dot < 0 ? "" : word.text.slice(0, dot), stage());
  if (!members.length) return null;
  const options = members.map((m): Completion => ({
    label: m.path.slice(m.path.lastIndexOf(".") + 1),
    type: m.kind === "function" ? "function" : "property",
    detail: m.signature,
    info: m.doc,
    boost: 10,
  }));
  return { from: word.from + dot + 1, options, validFor: /^[\w$]*$/ };
};

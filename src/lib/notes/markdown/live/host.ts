/** What the editor extensions need from the note pane. */
import { Facet, StateEffect, StateField, type EditorState } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import type { AppContext } from "vue";
import type { NoteContext } from "../context";
import type { LinkTarget } from "../links";

export interface LiveHost {
  appContext: AppContext;
  context: NoteContext;
  follow(link: LinkTarget, beside: boolean): void;
  /** Shows the target near the cursor. */
  preview(target: string, at: DOMRect): void;
}
export const liveHost = Facet.define<LiveHost, LiveHost>({ combine: (v) => v[0] });

/** The answers about the links changed. */
export const linksChanged = StateEffect.define();
/** Properties as text or as a form. */
export const showYaml = StateEffect.define<boolean>();
export const yamlShown = StateField.define<boolean>({
  create: () => false,
  update: (v, tr) => tr.effects.reduce((x, e) => (e.is(showYaml) ? e.value : x), v),
});

const focused = StateEffect.define();
/** Until the first focus the cursor is at the start by accident: nothing is shown as source because of it. */
const used = StateField.define<boolean>({
  create: () => false,
  update: (v, tr) => v || tr.effects.some((e) => e.is(focused)) || (tr.selection !== undefined && tr.isUserEvent("select")),
});
export const usage = [used, EditorView.focusChangeEffect.of((_, on) => (on ? focused.of(null) : null))];
export const isUsed = (state: EditorState) => state.field(used, false) ?? true;

/** Whether the cursor or the selection touches a range, whose source is then shown. */
export function touches(state: EditorState, from: number, to: number): boolean {
  return isUsed(state) && state.selection.ranges.some((r) => r.from <= to && r.to >= from);
}

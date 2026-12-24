/** Writes one property into the text of a note, touching nothing else of it. */
import { isAlias, isCollection } from "yaml";
import { watch } from "vue";
import { openNoteDoc, type NoteDocHandle } from "@/lib/notes/doc";
import { eolOf, nameOf, pairOf, pairsOf, parseMap, rootOf, setValue, type SimpleValue } from "@/lib/notes/yaml";

export type { SimpleValue };

/** The new text, or `null` when the property cannot be changed safely (invalid YAML, nested values). */
export function setProperty(body: string, name: string, value: SimpleValue): string | null {
  const eol = eolOf(body);
  const open = /^\uFEFF?---[ \t]*\r?\n/.exec(body);
  const rest = open ? /^(?:[\s\S]*?\r?\n)??(?=---[ \t]*(?:\r?\n|$))/.exec(body.slice(open[0].length)) : null;
  if (!open || !rest) {
    const bom = body.startsWith("\uFEFF") ? "\uFEFF" : "";
    return `${bom}---${eol}${setValue("", name, value, eol) ?? ""}---${eol}${body.slice(bom.length)}`;
  }
  const start = open[0].length;
  const yaml = rest[0];
  const doc = parseMap(yaml);
  const root = doc && rootOf(doc);
  if (!doc || root?.flow) return null;
  const pair = pairOf(root, name) ?? pairsOf(root).find((p) => nameOf(p).toLowerCase() === name.toLowerCase());
  if (pair && (isCollection(pair.value) || isAlias(pair.value))) return null;
  const next = setValue(yaml, pair ? nameOf(pair) : name, value, eol);
  return next === null ? null : body.slice(0, start) + next + body.slice(start + yaml.length);
}

const failure = (doc: NoteDocHandle) => Object.assign(new Error(doc.error.value?.message), doc.error.value);

/** Through the open document, so that a pane that shows the note sees the change. `false` if the YAML does not allow it. */
export async function writeProperty(noteId: string, name: string, value: SimpleValue): Promise<boolean> {
  const doc = openNoteDoc(noteId);
  try {
    if (!doc.meta.value) await new Promise<void>((resolve) => {
      const stop = watch([doc.meta, doc.error], ([meta, error]) => {
        if (!meta && !error) return;
        stop();
        resolve();
      }, { flush: "sync" });
    });
    if (!doc.meta.value) throw failure(doc);
    const next = setProperty(doc.body.value, name, value);
    if (next === null) return false;
    doc.set(next, {});
    if (!(await doc.flush()) && doc.error.value) throw failure(doc);
    return true;
  } finally {
    doc.release();
  }
}

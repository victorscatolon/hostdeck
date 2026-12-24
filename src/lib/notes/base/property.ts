/** Writes one property into the text of a note, touching nothing else of it. */
import { isAlias, isCollection, isMap, isScalar, parseDocument, stringify, type Pair } from "yaml";
import { watch } from "vue";
import { openNoteDoc, type NoteDocHandle } from "@/lib/notes/doc";

export type SimpleValue = string | number | boolean | null;

function write(value: SimpleValue): string {
  if (value === null) return "";
  // In quotes, line breaks do not depend on the indentation.
  if (typeof value === "string" && /[\r\n]/.test(value)) return JSON.stringify(value);
  return stringify(value, { lineWidth: 0 }).trimEnd();
}

/** The new text, or `null` when the property cannot be changed safely (invalid YAML, nested values). */
export function setProperty(body: string, name: string, value: SimpleValue): string | null {
  const eol = body.includes("\r\n") ? "\r\n" : "\n";
  const text = write(value);
  const line = (key: string) => `${write(key)}:${text && ` ${text}`}${eol}`;
  const open = /^\uFEFF?---[ \t]*\r?\n/.exec(body);
  const rest = open ? /^(?:[\s\S]*?\r?\n)??(?=---[ \t]*(?:\r?\n|$))/.exec(body.slice(open[0].length)) : null;
  if (!open || !rest) {
    const bom = body.startsWith("\uFEFF") ? "\uFEFF" : "";
    return `${bom}---${eol}${line(name)}---${eol}${body.slice(bom.length)}`;
  }
  const start = open[0].length;
  const yaml = rest[0];
  const doc = parseDocument(yaml);
  if (doc.errors.length || (doc.contents !== null && !isMap(doc.contents)) || (isMap(doc.contents) && doc.contents.flow)) return null;
  const pairs = (isMap(doc.contents) ? doc.contents.items : []) as Pair[];
  const keyOf = (p: Pair) => (isScalar(p.key) ? String(p.key.value) : "");
  const pair = pairs.find((p) => keyOf(p) === name) ?? pairs.find((p) => keyOf(p).toLowerCase() === name.toLowerCase());
  if (!pair) return body.slice(0, start) + yaml + line(name) + body.slice(start + yaml.length);
  const node = pair.value;
  if (isCollection(node) || isAlias(node)) return null;
  const range = isScalar(node) ? node.range : null;
  const key = isScalar(pair.key) ? pair.key.range : null;
  if (!key) return null;
  let [from, to] = range ? [range[0], range[1]] : [key[1], key[1]];
  if (from === to) {
    // No value: right after the colon.
    from = to = yaml.indexOf(":", key[1]) + 1;
    if (from === 0) return null;
  }
  const old = yaml.slice(from, to);
  const lead = text && /:$/.test(yaml.slice(0, from)) ? " " : "";
  // A block (`|`) ends with the line itself.
  const tail = /\r?\n$/.exec(old)?.[0] ?? "";
  if (!text) while (yaml[from - 1] === " ") from--;
  return body.slice(0, start) + yaml.slice(0, from) + lead + text + tail + yaml.slice(to) + body.slice(start + yaml.length);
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

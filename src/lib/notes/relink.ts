import { parseNote } from "./markdown/grammar";
import { classifyUrl, targetLabel } from "./markdown/links";
import { normalizeEol } from "./markdown/scan";

/** Makes the links to `target` point to `path`, still showing what they showed. `null` if there are none. */
export function relink(body: string, target: string, path: string): string | null {
  const text = normalizeEol(body);
  const wanted = target.trim();
  const edits: { from: number; to: number; insert: string }[] = [];
  parseNote(text).iterate({
    enter({ name, from, to, node }) {
      const parent = node.parent;
      const written = text.slice(from, to);
      if (name === "WikiTarget" && written.trim() === wanted) {
        const at = written.indexOf("#");
        let insert = path + (at < 0 ? "" : written.slice(at).trimEnd());
        if (parent?.name === "WikiLink" && !parent.getChild("WikiAlias")) {
          let cell = parent.parent;
          while (cell && !cell.name.startsWith("Table")) cell = cell.parent;
          // Inside a table the bar would start another cell.
          insert += `${cell ? "\\|" : "|"}${targetLabel(written)}`;
        }
        edits.push({ from, to, insert });
      } else if (name === "URL" && /^(Link|Image)$/.test(parent?.name ?? "")) {
        const link = classifyUrl(written);
        if (link.type !== "note" || link.target.trim() !== wanted) return;
        const url = written.replace(/^<([\s\S]*)>$/, "$1");
        const at = url.indexOf("#");
        const extension = /\.md$/i.exec(at < 0 ? url : url.slice(0, at))?.[0] ?? "";
        const encoded = encodeURI(path).replace(/[()]/g, (c) => (c === "(" ? "%28" : "%29"));
        edits.push({ from, to, insert: encoded + extension + (at < 0 ? "" : url.slice(at).replace(/ /g, "%20")) });
      }
    },
  });
  if (!edits.length) return null;
  let out = text;
  for (const e of edits.sort((a, b) => b.from - a.from)) out = out.slice(0, e.from) + e.insert + out.slice(e.to);
  return body.includes("\r\n") ? out.replace(/\n/g, "\r\n") : out;
}

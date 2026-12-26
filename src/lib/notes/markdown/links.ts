/** What the text of a link means. Nothing here opens anything. */
export type LinkTarget =
  | { type: "note"; /** `path#subpath`, as `notesResolve` expects. */ target: string }
  | { type: "external"; url: string }
  | { type: "entity"; kind: "host" | "database"; id: string }
  /** Schemes that never leave a note: `file:`, `javascript:`, other apps. */
  | { type: "blocked"; url: string };

const decode = (text: string) => {
  try {
    return decodeURIComponent(text);
  } catch {
    return text;
  }
};

/** Destination written in `[text](url)`, without the angle brackets. */
export function classifyUrl(raw: string): LinkTarget {
  const url = raw.trim().replace(/^<([\s\S]*)>$/, "$1");
  const entity = /^(?:portopus|hostdeck):\/\/(host|database)\/([^/?#\s]+)\/?$/i.exec(url);
  if (entity) return { type: "entity", kind: entity[1].toLowerCase() as "host" | "database", id: decode(entity[2]) };
  if (/^(https?:\/\/|mailto:)./i.test(url)) return { type: "external", url };
  if (/^www\./i.test(url)) return { type: "external", url: `https://${url}` };
  if (/^[^\s@/]+@[^\s@/]+\.[^\s@/]+$/.test(url)) return { type: "external", url: `mailto:${url}` };
  // The backslashes are for `\\server\share` and what browsers read as `//`.
  if (/^([a-z][a-z0-9+.-]*:|[\\/]{2})/i.test(url)) return { type: "blocked", url };
  const hash = url.indexOf("#");
  const path = decode(hash < 0 ? url : url.slice(0, hash));
  return { type: "note", target: path + (hash < 0 ? "" : decode(url.slice(hash))) };
}

export interface WikiTarget {
  path: string;
  /** With the `#`; empty if there is none. */
  subpath: string;
}
export function splitTarget(target: string): WikiTarget {
  const at = target.indexOf("#");
  return at < 0 ? { path: target.trim(), subpath: "" } : { path: target.slice(0, at).trim(), subpath: target.slice(at).trim() };
}
/** Text of a link without an alias: `Note > Part`. */
export const targetLabel = (target: string) => {
  const { path, subpath } = splitTarget(target);
  return [path.replace(/\.md$/i, ""), ...subpath.split("#").filter(Boolean)].filter(Boolean).join(" > ");
};

export interface ImageSize {
  width: number;
  height?: number;
}
/** `300` or `300x200`, in the alias of an embed or in the last part of the text of an image. */
export function imageSize(text: string): ImageSize | null {
  const m = /^\s*(\d{1,5})(?:x(\d{1,5}))?\s*$/.exec(text);
  return m ? { width: Number(m[1]), ...(m[2] ? { height: Number(m[2]) } : {}) } : null;
}

const IMAGE = /\.(png|jpe?g|gif|webp|svg|bmp|avif|ico)$/i;
export const isImageName = (name: string) => IMAGE.test(name);
/** Text safe inside `[...]` of a Markdown link. */
export const escapeLabel = (text: string) => text.replace(/[[\]\\]/g, "\\$&");
export const entityLink = (kind: "host" | "database", id: string, name: string) => `[${escapeLabel(name)}](portopus://${kind}/${encodeURIComponent(id)})`;

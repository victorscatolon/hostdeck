/** Text of the cards: how it is shown and how someone is called while writing. */

/** A mention and an attachment have addresses only the tool understands. */
export const readable = (markdown: string) => markdown.replace(/\[(@(?:\\.|[^\]\\])*)\]\(mention:[^)\s]*\)/g, "**$1**").replace(/!\[((?:\\.|[^\]\\])*)\]\(<attachment:[^>]*>\)/g, "*$1*");

/** What was typed after the `@` right before the cursor, and where it starts. */
export function mentionAt(text: string, cursor: number): { from: number; search: string } | null {
  const found = /(?:^|[\s(])@([\p{L}\p{N}._-]{0,30}(?: [\p{L}\p{N}._-]{1,30})?)$/u.exec(text.slice(0, cursor));
  return found ? { from: cursor - found[1].length - 1, search: found[1] } : null;
}

/** Names Windows keeps for devices, with any extension. */
const DEVICE = /^(con|prn|aux|nul|com\d|lpt\d)(\.|$)/i;
/** The name of a file comes from other people: only its last part is suggested, and only as a name. */
export function safeName(name: string): string {
  const last = name.split(/[\\/]/).at(-1)!;
  const clean = last.replace(/[<>:"|?*\p{Cc}\p{Cf}]/gu, "_").replace(/^[. ]+|[. ]+$/g, "");
  return DEVICE.test(clean) ? `_${clean}` : clean || "file";
}

const IMAGE = /\.(png|jpe?g|gif|webp|bmp|avif)$/i;
export const isImage = (file: { name: string; mime: string }) => (file.mime ? /^image\/(png|jpeg|gif|webp|bmp|avif)$/.test(file.mime) : IMAGE.test(file.name));

/** Sample notebooks. The notes are the files in the folders next to this one. */
import type { Note } from "@/ipc/bindings/Note";
import type { Notebook } from "@/ipc/bindings/Notebook";
import type { NoteFile } from "@/ipc/bindings/NoteFile";
import type { NoteFolder } from "@/ipc/bindings/NoteFolder";
import type { NoteFormat } from "@/ipc/bindings/NoteFormat";
import { now } from "../data";

const texts = import.meta.glob<string>("./{infrastructure,personal}/**/*.{md,canvas,base}", { query: "?raw", import: "default", eager: true });
const day = 86_400_000;

export interface Sample {
  notebooks: Notebook[];
  folders: NoteFolder[];
  notes: Note[];
  files: NoteFile[];
  /** By `contentId`. */
  contents: Map<string, Uint8Array<ArrayBuffer>>;
  versions: { id: string; noteId: string; at: number; body: string }[];
}

export const newNotebook = (patch: Partial<Notebook>): Notebook => ({
  id: "", name: "", color: null, sort: 0, dailyFolder: "", dailyFormat: "YYYY-MM-DD", dailyTemplate: null, templatesFolder: "Templates", attachmentsFolder: "Attachments", propertyTypes: {}, bookmarks: [], ...patch,
});
const FORMATS: Record<string, NoteFormat> = { md: "markdown", canvas: "canvas", base: "base" };
export const slug = (s: string) => s.toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-|-$/g, "");

const MIME: Record<string, string> = {
  png: "image/png", jpg: "image/jpeg", jpeg: "image/jpeg", gif: "image/gif", webp: "image/webp", avif: "image/avif", svg: "image/svg+xml", pdf: "application/pdf",
  mp3: "audio/mpeg", wav: "audio/wav", m4a: "audio/mp4", ogg: "audio/ogg", mp4: "video/mp4", webm: "video/webm", txt: "text/plain", csv: "text/csv", json: "application/json",
};
export const mimeOf = (name: string) => MIME[name.slice(name.lastIndexOf(".") + 1).toLowerCase()] ?? "application/octet-stream";
/** Not a real hash: only its shape matters here. */
export function digest(data: Uint8Array): string {
  let h = 0x811c9dc5;
  let out = "";
  for (let i = 0; i < data.length; i++) h = Math.imul(h ^ data[i], 0x01000193) >>> 0;
  for (let i = 0; i < 8; i++) out += (h = Math.imul(h ^ (i + data.length), 0x01000193) >>> 0).toString(16).padStart(8, "0");
  return out;
}

function png(width: number, height: number, draw: (c: CanvasRenderingContext2D) => void): Uint8Array<ArrayBuffer> {
  const canvas = document.createElement("canvas");
  canvas.width = width;
  canvas.height = height;
  draw(canvas.getContext("2d")!);
  return Uint8Array.from(atob(canvas.toDataURL("image/png").split(",")[1]), (c) => c.charCodeAt(0));
}
const rack = () => png(640, 400, (c) => {
  c.fillStyle = "#1f2733";
  c.fillRect(0, 0, 640, 400);
  for (let i = 0; i < 9; i++) {
    c.fillStyle = i % 3 ? "#39465a" : "#2c5b7a";
    c.fillRect(120, 24 + i * 40, 400, 32);
    for (let led = 0; led < 4; led++) {
      c.fillStyle = (i + led) % 5 ? "#5fd38d" : "#e3b341";
      c.fillRect(140 + led * 18, 36 + i * 40, 8, 8);
    }
  }
});
const certificate = () => png(480, 300, (c) => {
  c.fillStyle = "#f4efe2";
  c.fillRect(0, 0, 480, 300);
  c.strokeStyle = "#7a6a3f";
  c.lineWidth = 8;
  c.strokeRect(20, 20, 440, 260);
  c.fillStyle = "#3f3a2c";
  c.font = "24px sans-serif";
  c.fillText("Certificate", 60, 90);
  c.fillRect(60, 120, 280, 6);
  c.fillRect(60, 145, 220, 6);
  c.fillStyle = "#b0413e";
  c.beginPath();
  c.arc(380, 200, 36, 0, 7);
  c.fill();
});
const TRAFFIC = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 480 160" width="480" height="160"><rect width="480" height="160" fill="#eef3f7"/><path d="M0 130 L60 110 L120 118 L180 70 L240 84 L300 40 L360 58 L420 30 L480 46 V160 H0Z" fill="#9cc4e4"/><path d="M0 130 L60 110 L120 118 L180 70 L240 84 L300 40 L360 58 L420 30 L480 46" fill="none" stroke="#2a6f9e" stroke-width="3"/><text x="16" y="28" font-family="sans-serif" font-size="14" fill="#234">Requests per minute</text></svg>`;

function pdf(line: string): string {
  const stream = `BT /F1 24 Tf 72 720 Td (${line}) Tj ET`;
  const objects = [
    "<< /Type /Catalog /Pages 2 0 R >>",
    "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
    "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>",
    `<< /Length ${stream.length} >>\nstream\n${stream}\nendstream`,
    "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
  ];
  let out = "%PDF-1.4\n";
  const offsets = objects.map((o, i) => {
    const at = out.length;
    out += `${i + 1} 0 obj\n${o}\nendobj\n`;
    return at;
  });
  const start = out.length;
  out += `xref\n0 ${objects.length + 1}\n0000000000 65535 f \n${offsets.map((o) => `${String(o).padStart(10, "0")} 00000 n \n`).join("")}`;
  return `${out}trailer\n<< /Size ${objects.length + 1} /Root 1 0 R >>\nstartxref\n${start}\n%%EOF\n`;
}

export function samples(empty: boolean, large: number): Sample {
  const out: Sample = { notebooks: [], folders: [], notes: [], files: [], contents: new Map(), versions: [] };
  if (empty) return out;
  const encoder = new TextEncoder();
  const ensure = (notebookId: string, path: string): string | null => {
    let parentId: string | null = null;
    let id = `f-${notebookId.slice(3)}`;
    for (const name of path.split("/").filter(Boolean)) {
      id += `-${slug(name)}`;
      if (!out.folders.some((f) => f.id === id)) out.folders.push({ id, notebookId, parentId, name });
      parentId = id;
    }
    return parentId;
  };
  const add = (notebookId: string, path: string, body: string, age: number) => {
    const cut = path.lastIndexOf("/");
    const dot = path.lastIndexOf(".");
    const name = path.slice(cut + 1, dot);
    const format = FORMATS[path.slice(dot + 1)];
    const id = `n-${slug(name)}${format === "markdown" ? "" : `-${format}`}`;
    out.notes.push({ id, notebookId, folderId: ensure(notebookId, path.slice(0, Math.max(0, cut))), name, format, body, createdAt: now - (age + 30) * day, updatedAt: now - age * day, trashedAt: null });
    return id;
  };

  out.notebooks.push(
    newNotebook({
      id: "nb-infra", name: "Infrastructure", color: "blue", sort: 0, dailyFolder: "Daily", dailyTemplate: "Templates/Daily note",
      propertyTypes: { tags: "tags", aliases: "list", reviewed: "date", severity: "number", minutes: "number", automated: "checkbox", due: "datetime", start: "date", budget: "number", done: "checkbox", area: "text", team: "list", mood: "number" },
      bookmarks: [
        { type: "note", id: "n-on-call-guide", subpath: null, title: null },
        { type: "note", id: "n-failover", subpath: "#Before you start", title: "Before a failover" },
        { type: "folder", id: "f-infra-runbooks" },
        { type: "search", query: "tag:#todo" },
      ],
    }),
    newNotebook({ id: "nb-personal", name: "Personal", color: "green", sort: 1 }),
  );
  let age = 0;
  for (const [path, body] of Object.entries(texts)) {
    const [, folder, rest] = /^\.\/(\w+)\/(.+)$/.exec(path)!;
    add(folder === "personal" ? "nb-personal" : "nb-infra", rest, body.replaceAll("\r\n", "\n"), (age = (age + 1.37) % 40));
  }
  const attachments = ensure("nb-infra", "Attachments");
  for (const [name, data] of [["rack.png", rack()], ["certificate.png", certificate()], ["web-traffic.svg", encoder.encode(TRAFFIC)], ["storage-contract.pdf", encoder.encode(pdf("Storage contract"))]] as const) {
    const contentId = digest(data).slice(0, 32);
    out.contents.set(contentId, data);
    out.files.push({ id: `a-${slug(name)}`, notebookId: "nb-infra", folderId: attachments, name, mime: mimeOf(name), size: data.length, contentId, sha256: digest(data), createdAt: now - 12 * day, trashedAt: null });
  }
  out.notes.push({ id: "n-old-checklist", notebookId: "nb-infra", folderId: null, name: "Old checklist", format: "markdown", body: "# Old checklist\n\nReplaced by [[On-call guide]].\n", createdAt: now - 300 * day, updatedAt: now - 60 * day, trashedAt: now - 3 * day });
  const guide = out.notes.find((n) => n.id === "n-on-call-guide")!.body;
  out.versions.push(
    { id: "v-1", noteId: "n-on-call-guide", at: now - 9 * day, body: guide.replace(/\n## Severity[\s\S]*$/, "\n") },
    { id: "v-2", noteId: "n-on-call-guide", at: now - 5 * day, body: guide.replace("15 minutes", "30 minutes") },
  );

  if (large > 0) {
    out.notebooks.unshift(newNotebook({ id: "nb-large", name: "Large", sort: -1, dailyFolder: "Folder 0" }));
    const words = "server backup deploy index query release network disk alert memory queue cache restart window customer order payment report review change".split(" ");
    const word = (n: number) => words[n % words.length];
    for (let i = 0; i < large; i++) {
      const paragraphs = Array.from({ length: 6 + (i % 9) }, (_, k) => `## Part ${k + 1}\n\n${Array.from({ length: 60 }, (_, w) => word(i * 7 + k * 13 + w * (3 + (i % 5)))).join(" ")}. See [[Note ${(i * 31 + k * 17) % large}]] and #${word(i + k)}.\n`);
      const folderId = `f-large-${i % 100}`;
      if (i < 100) out.folders.push({ id: folderId, notebookId: "nb-large", parentId: i < 20 ? null : `f-large-${i % 20}`, name: `Folder ${i}` });
      out.notes.push({ id: `n-large-${i}`, notebookId: "nb-large", folderId, name: `Note ${i}`, format: "markdown", body: `---\ntags: [${word(i)}]\nnumber: ${i}\n---\n# Note ${i}\n\n${paragraphs.join("\n")}`, createdAt: now - i * 60_000, updatedAt: now - i * 60_000, trashedAt: null });
    }
  }
  return out;
}

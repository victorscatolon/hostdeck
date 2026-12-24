import type { NoteFile } from "@/ipc/bindings/NoteFile";

export type MediaKind = "image" | "audio" | "video" | "other";
export function mediaKind(file: Pick<NoteFile, "mime">): MediaKind {
  const kind = file.mime.split("/")[0];
  return kind === "image" || kind === "audio" || kind === "video" ? kind : "other";
}

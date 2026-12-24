/**
 * Places that accept notes and attachments dropped on them. The drag itself uses pointer events
 * (see `lib/file-drag.ts`: WebView2 blocks the native one), so whoever drags calls `dropNoteItems` at the end.
 */
import type { NoteItemRef } from "@/ipc/bindings/NoteItemRef";

export interface NoteDropTarget {
  /** Client coordinates. */
  drop(items: NoteItemRef[], x: number, y: number): void;
}
const targets = new Map<Element, NoteDropTarget>();

export function registerNoteDrop(el: Element, target: NoteDropTarget): () => void {
  targets.set(el, target);
  return () => targets.delete(el);
}
function find(x: number, y: number): NoteDropTarget | undefined {
  for (let el = document.elementFromPoint(x, y); el; el = el.parentElement) {
    const target = targets.get(el);
    if (target) return target;
  }
  return undefined;
}
export const canDropNoteItems = (x: number, y: number) => !!find(x, y);
/** `false` if nothing at the point accepts them. */
export function dropNoteItems(items: NoteItemRef[], x: number, y: number): boolean {
  const target = find(x, y);
  target?.drop(items, x, y);
  return !!target;
}

/** Unsaved requests of a pane that was taken down by the lock. They only exist in memory, by the id of the pane. */
import type { OpenRequest } from "@/lib/layout";

interface Kept {
  open: OpenRequest[];
  active: number;
}
const kept = new Map<string, Kept>();
export const keepPane = (leafId: string, state: Kept) => void kept.set(leafId, state);
export function takePane(leafId: string): Kept | undefined {
  const state = kept.get(leafId);
  kept.delete(leafId);
  return state;
}

/** What this device is. The simulator answers the same way, by its user agent and its size. */
import { ref } from "vue";

export const isAndroid = typeof navigator !== "undefined" && /Android/i.test(navigator.userAgent);

/** Narrower than any window of a computer may be: one thing at a time on the screen. */
const narrow = typeof matchMedia === "function" ? matchMedia("(max-width: 719px)") : null;
export const compact = ref(narrow?.matches ?? false);
narrow?.addEventListener("change", (e) => (compact.value = e.matches));

/** Height of a row that is a target for a finger or for a mouse. */
export const rowHeight = (mouse: number) => (isAndroid ? Math.max(40, mouse) : mouse);

/** A finger scrolls: it neither selects on touching nor drags. */
export const isTouch = (e: Event) => "pointerType" in e && e.pointerType === "touch";
/** Marks the page, so that the styles grow what is touched. */
export function markPlatform() {
  if (isAndroid) document.documentElement.dataset.touch = "";
}

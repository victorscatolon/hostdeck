/** Tooltips of the app: `v-tip` marks the element and `TooltipHost.vue` draws the only one on screen. */
import { shallowRef, type Directive } from "vue";

export type TipSide = "top" | "bottom" | "left" | "right";
export interface Tip {
  text: string;
  /** Shortcut, already in the format of the system. */
  combo?: string;
  /** Second line, such as an address. */
  detail?: string;
  /** Preferred: it goes to the other side when there is no room. */
  side?: TipSide;
}
type TipValue = Tip | string | null | undefined;

const tips = new WeakMap<Element, Tip>();
export const shown = shallowRef<{ el: HTMLElement; tip: Tip } | null>(null);
export const TIP_ID = "app-tooltip";

/** A short wait to appear; moving to a neighbour right after shows it at once. */
const WAIT = 350;
const AGAIN = 250;
let timer: ReturnType<typeof setTimeout> | undefined;
let waiting: HTMLElement | null = null;
let hiddenAt = -Infinity;

function set(el: HTMLElement, value: TipValue) {
  const tip = typeof value === "string" ? { text: value } : value;
  if (tip?.text) {
    tips.set(el, tip);
    el.dataset.tip = "";
    if (shown.value?.el === el) shown.value = { el, tip };
  } else drop(el);
}
function drop(el: HTMLElement) {
  tips.delete(el);
  delete el.dataset.tip;
  if (shown.value?.el === el || waiting === el) hideTip();
}
export const vTip: Directive<HTMLElement, TipValue> = {
  mounted: (el, { value }) => set(el, value),
  updated: (el, { value }) => set(el, value),
  beforeUnmount: drop,
};

function show(el: HTMLElement) {
  const tip = tips.get(el);
  // The open menu of the button already says what it is.
  if (!tip || !el.isConnected || (el.ariaHasPopup && el.ariaExpanded === "true")) return;
  shown.value = { el, tip };
  if (!el.hasAttribute("aria-describedby") && (tip.combo ?? tip.detail ?? (tip.text !== el.ariaLabel || undefined))) el.setAttribute("aria-describedby", TIP_ID);
}
export function hideTip() {
  clearTimeout(timer);
  waiting = null;
  const el = shown.value?.el;
  if (!el) return;
  if (el.getAttribute("aria-describedby") === TIP_ID) el.removeAttribute("aria-describedby");
  shown.value = null;
  hiddenAt = performance.now();
}
const marked = (e: Event) => (e.target instanceof Element ? e.target.closest<HTMLElement>("[data-tip]") : null);

/** One set of listeners for the whole window. Returns how to remove them. */
export function followTips(): () => void {
  const over = (e: PointerEvent) => {
    const el = marked(e);
    if (el === (shown.value?.el ?? waiting)) return;
    hideTip();
    // With a button pressed, something is being dragged or selected.
    if (!el || e.pointerType === "touch" || e.buttons) return;
    if (performance.now() - hiddenAt < AGAIN) return show(el);
    waiting = el;
    timer = setTimeout(() => {
      waiting = null;
      show(el);
    }, WAIT);
  };
  const leave = (e: PointerEvent) => e.relatedTarget === null && hideTip();
  const focus = (e: FocusEvent) => {
    const el = marked(e);
    if (el && el === e.target && el.matches(":focus-visible")) {
      hideTip();
      show(el);
    }
  };
  const key = (e: KeyboardEvent) => e.key !== "Tab" && hideTip();
  const all = { capture: true, passive: true };
  document.addEventListener("pointerover", over, all);
  document.addEventListener("pointerout", leave, all);
  document.addEventListener("pointerdown", hideTip, all);
  document.addEventListener("focusin", focus, all);
  document.addEventListener("focusout", hideTip, all);
  document.addEventListener("keydown", key, all);
  document.addEventListener("scroll", hideTip, all);
  addEventListener("blur", hideTip);
  addEventListener("resize", hideTip);
  return () => {
    hideTip();
    document.removeEventListener("pointerover", over, all);
    document.removeEventListener("pointerout", leave, all);
    document.removeEventListener("pointerdown", hideTip, all);
    document.removeEventListener("focusin", focus, all);
    document.removeEventListener("focusout", hideTip, all);
    document.removeEventListener("keydown", key, all);
    document.removeEventListener("scroll", hideTip, all);
    removeEventListener("blur", hideTip);
    removeEventListener("resize", hideTip);
  };
}

interface Box {
  left: number;
  top: number;
  width: number;
  height: number;
}
const GAP = 8;
const MARGIN = 6;
const OPPOSITE = { top: "bottom", bottom: "top", left: "right", right: "left" } as const;
/** Where the tooltip goes, inside the window, and where its arrow points, from its own corner. */
export function placeTip(at: Box, tip: { width: number; height: number }, view: { width: number; height: number }, wanted: TipSide) {
  const room = { top: at.top, left: at.left, bottom: view.height - at.top - at.height, right: view.width - at.left - at.width };
  const needed = (s: TipSide) => (s === "top" || s === "bottom" ? tip.height : tip.width) + GAP + MARGIN;
  const other = OPPOSITE[wanted];
  const side = room[wanted] < needed(wanted) && room[other] > room[wanted] ? other : wanted;
  const clamp = (v: number, size: number, max: number) => Math.max(MARGIN, Math.min(v, max - size - MARGIN));
  const middle = { x: at.left + at.width / 2, y: at.top + at.height / 2 };
  const across = side === "top" || side === "bottom";
  const left = across ? clamp(middle.x - tip.width / 2, tip.width, view.width) : side === "right" ? at.left + at.width + GAP : at.left - tip.width - GAP;
  const top = across ? (side === "bottom" ? at.top + at.height + GAP : at.top - tip.height - GAP) : clamp(middle.y - tip.height / 2, tip.height, view.height);
  return { side, left: Math.round(left), top: Math.round(top), arrow: Math.round(across ? middle.x - left : middle.y - top) };
}

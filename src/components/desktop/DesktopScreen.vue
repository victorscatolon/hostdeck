<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, useId, watch } from "vue";
import { useI18n } from "vue-i18n";
import type { DesktopInput } from "@/ipc/bindings/DesktopInput";
import { deviceKeys } from "@/ipc/commands";
import type { DesktopProtocol } from "@/ipc/bindings/DesktopProtocol";
import { displayCombo } from "@/lib/combo";
import { cursorCss } from "@/lib/desktop/cursor";
import { isLeave, isPaste, LEAVE_COMBO, RemoteKeyboard } from "@/lib/desktop/keyboard";
import { Painter } from "@/lib/desktop/painter";
import { Buttons, Wheel } from "@/lib/desktop/pointer";
import { NO_ZOOM, TouchMouse, type Zoom } from "@/lib/desktop/touch";
import { isAndroid, isTouch } from "@/lib/platform";
import { layout, resolutionFor, toRemote, type ScaleMode } from "@/lib/desktop/view";
import type { Frame, RemoteCursor, Size } from "@/lib/desktop/wire";

/** The remote screen, and the keyboard and mouse over it. `interactive` is whether they may be sent now. */
const props = defineProps<{ name: string; protocol: DesktopProtocol; mode: ScaleMode; interactive: boolean; shown: boolean; frameless: boolean; modifiers?: { ctrl: boolean; alt: boolean } }>();
const emit = defineEmits<{
  input: [event: DesktopInput, repeat: boolean];
  /** Before a paste, and when the keyboard starts going to the remote computer. */
  clipboard: [];
  /** The held modifiers were used. */
  modified: [];
  /** The user asked for the keyboard back. */
  leave: [];
  /** Resolution that fills the space there is. */
  space: [size: Size];
}>();
const { t } = useI18n();

const box = ref<HTMLElement | null>(null);
const canvas = ref<HTMLCanvasElement | null>(null);
const keys = ref<HTMLTextAreaElement | null>(null);
const hintId = useId();

const space = ref<Size>({ width: 0, height: 0 });
const ratio = ref(devicePixelRatio);
const screen = ref<Size | null>(null);
const drawn = computed(() => (screen.value && space.value.width ? layout(screen.value, space.value, props.mode, ratio.value) : null));
let painter: Painter | undefined;
let observer: ResizeObserver | undefined;
let density: MediaQueryList | undefined;

function measure() {
  const el = box.value;
  // Hidden: keeps the last size.
  if (!el?.clientWidth || !el.clientHeight) return;
  space.value = { width: el.clientWidth, height: el.clientHeight };
  emit("space", resolutionFor(space.value, ratio.value));
}
/** The window moved to a monitor with another scale, or the scale changed. */
function followDensity() {
  density?.removeEventListener("change", followDensity);
  ratio.value = devicePixelRatio;
  density = matchMedia(`(resolution: ${devicePixelRatio}dppx)`);
  density.addEventListener("change", followDensity);
  measure();
}

const cursor = ref("default");
const captured = ref(false);
const keyboard = computed(() => new RemoteKeyboard({ protocol: props.protocol, send: (event, repeat) => emit("input", event, repeat) }));
const buttons = new Buttons();
const wheel = new Wheel();
let last = { x: 0, y: 0 };

function release() {
  keyboard.value.reset();
  buttons.reset();
  if (keys.value) keys.value.value = "";
  emit("input", { type: "releaseAll" }, false);
}
// Synchronous: what comes next, such as a locked vault, may take the focus without telling.
watch(() => props.interactive, (now) => {
  if (now) return;
  captured.value = false;
  release();
}, { flush: "sync" });

/** Said once, the first time the keys stop going to the app. */
const hinting = ref(false);
let hinted = false;
let hintTimer: ReturnType<typeof setTimeout> | undefined;
function onFocus() {
  captured.value = true;
  emit("clipboard");
  if (hinted) return;
  hinted = hinting.value = true;
  hintTimer = setTimeout(() => (hinting.value = false), 6000);
}
function onBlur() {
  captured.value = false;
  release();
}

function onDown(e: KeyboardEvent) {
  if (!props.interactive) return;
  e.stopPropagation();
  if (isLeave(e)) {
    e.preventDefault();
    release();
    hinting.value = false;
    return emit("leave");
  }
  if (!e.repeat && isPaste(e)) emit("clipboard");
  if (keyboard.value.down(e)) e.preventDefault();
}
function onUp(e: KeyboardEvent) {
  if (!props.interactive) return;
  e.stopPropagation();
  e.preventDefault();
  keyboard.value.up(e);
}
/** Engines disagree on which event ends a composition; whatever comes first takes the text. */
function takeText() {
  const el = keys.value;
  if (!el?.value) return;
  const text = el.value;
  el.value = "";
  if (!props.interactive) return;
  const held = props.modifiers;
  if (held && (held.ctrl || held.alt) && text.length === 1) {
    press({ key: text, code: /[a-z]/i.test(text) ? `Key${text.toUpperCase()}` : /\d/.test(text) ? `Digit${text}` : "" }, held);
    return emit("modified");
  }
  keyboard.value.text(text);
}

/** The picture enlarged by the fingers, over its place in the pane. */
const zoom = ref<Zoom>(NO_ZOOM);
const remote = (at: { clientX: number; clientY: number }) => toRemote(at, canvas.value!.getBoundingClientRect(), screen.value!);
const touch = new TouchMouse(
  () => {
    // The place without the zoom, which moves from the top left corner.
    const r = canvas.value!.getBoundingClientRect();
    const { scale, x, y } = zoom.value;
    return { left: r.left - x, top: r.top - y, width: r.width / scale, height: r.height / scale };
  },
  {
    pointer: (at, pressed) => {
      if (!canvas.value || !screen.value || !props.interactive) return;
      keyboard.value.flush();
      last = remote(at);
      emit("input", { type: "pointer", ...last, buttons: pressed }, false);
    },
    wheel: (at, dx, dy) => canvas.value && screen.value && props.interactive && emit("input", { type: "wheel", ...remote(at), dx, dy }, false),
    zoom: (value) => (zoom.value = value),
  },
);
function onTouch(e: PointerEvent) {
  if (e.type === "pointerdown") {
    canvas.value?.setPointerCapture(e.pointerId);
    touch.down(e);
  } else if (e.type === "pointermove") touch.move(e);
  else touch.up(e);
}

function onPointer(e: PointerEvent) {
  if (!props.interactive || !canvas.value || !screen.value) return;
  if (isTouch(e)) return onTouch(e);
  if (e.type === "pointerdown") {
    focus();
    // Keeps the drag when it leaves the screen, or the window.
    canvas.value.setPointerCapture(e.pointerId);
  }
  // A click with Ctrl must find it pressed.
  if (e.button >= 0) keyboard.value.flush();
  last = toRemote(e, canvas.value.getBoundingClientRect(), screen.value);
  emit("input", { type: "pointer", ...last, buttons: buttons.update(e) }, false);
}
function onCancel() {
  touch.reset();
  buttons.reset();
  if (props.interactive) emit("input", { type: "pointer", ...last, buttons: 0 }, false);
}
function onWheel(e: WheelEvent) {
  // Without control of the remote computer, the wheel moves the view.
  if (!props.interactive || !canvas.value || !screen.value) return;
  e.preventDefault();
  const steps = wheel.add(e);
  if (!steps) return;
  keyboard.value.flush();
  emit("input", { type: "wheel", ...toRemote(e, canvas.value.getBoundingClientRect(), screen.value), ...steps }, false);
}

/** On a phone it would open the keyboard, which has its own button. */
const focus = () => (isAndroid ? undefined : keys.value?.focus({ preventScroll: true }));
/** Must come from a touch, or the system does not open it. */
function type() {
  keys.value?.focus({ preventScroll: true });
  void deviceKeys(true, true).catch(() => undefined);
}
/** A key of the bar over the keyboard. */
function press(key: { key: string; code: string }, mods: { ctrl: boolean; alt: boolean }) {
  if (!props.interactive) return;
  const send = (k: { key: string; code: string }, down: boolean) => emit("input", { type: "key", ...k, down }, false);
  const held = [...(mods.ctrl ? [{ key: "Control", code: "ControlLeft" }] : []), ...(mods.alt ? [{ key: "Alt", code: "AltLeft" }] : [])];
  held.forEach((k) => send(k, true));
  // Only a symbol depends on the layout of the remote computer.
  const plain = Array.from(key.key).length === 1 && !held.length ? { key: key.key, code: "" } : key;
  send(plain, true);
  send(plain, false);
  held.reverse().forEach((k) => send(k, false));
}
defineExpose({
  focus,
  type,
  press,
  captured,
  draw: (frame: Frame, done: () => void) => painter?.add(frame, done),
  setCursor: (value: RemoteCursor) => (cursor.value = cursorCss(value)),
  /** For a new session. */
  clear: () => {
    painter?.clear();
    cursor.value = "default";
  },
});

watch(() => props.shown, (shown) => painter && (painter.shown = shown));
onMounted(() => {
  painter = new Painter(canvas.value!, (size) => (screen.value = size));
  painter.shown = props.shown;
  followDensity();
  observer = new ResizeObserver(measure);
  observer.observe(box.value!);
  // The focus stays where it was when the window loses it, and not every engine sends `blur`.
  addEventListener("blur", release);
});
onBeforeUnmount(() => {
  removeEventListener("blur", release);
  observer?.disconnect();
  density?.removeEventListener("change", followDensity);
  clearTimeout(hintTimer);
  keyboard.value.reset();
  painter?.clear();
  touch.reset();
});
</script>
<template>
  <div class="relative h-full" :class="!frameless && ['border-2', captured ? 'border-accent' : 'border-transparent']" :data-captured="captured">
    <div ref="box" class="absolute inset-0" />
    <div class="absolute inset-0 grid" :class="mode === 'real' ? 'overflow-auto' : 'overflow-hidden'" @click.self="focus">
      <canvas
        ref="canvas"
        aria-hidden="true"
        class="m-auto block"
        :class="interactive && 'touch-none'"
        :style="{ width: `${drawn?.width ?? 0}px`, height: `${drawn?.height ?? 0}px`, imageRendering: drawn?.sharp ? 'pixelated' : 'auto', cursor: interactive ? cursor : 'default', ...(zoom.scale > 1 && { transform: `translate(${zoom.x}px, ${zoom.y}px) scale(${zoom.scale})`, transformOrigin: '0 0' }) }"
        @pointerdown="onPointer"
        @pointermove="onPointer"
        @pointerup="onPointer"
        @pointercancel="onCancel"
        @mousedown.prevent
        @mouseup.prevent
        @auxclick.prevent
        @contextmenu.prevent
        @wheel="onWheel"
      />
    </div>
    <!-- A text field, because only there the browser composes accents and other alphabets. RDP sends positions, and in a
         read-only field no input method gets in the way of them. -->
    <textarea
      v-if="interactive"
      ref="keys"
      data-capture-keys
      class="pointer-events-none absolute bottom-0 left-1/2 size-px resize-none opacity-0"
      :readonly="protocol === 'rdp' && !isAndroid"
      :aria-label="t('desktop.pane.screen', { name })"
      :aria-describedby="hintId"
      autocomplete="off"
      autocapitalize="off"
      autocorrect="off"
      spellcheck="false"
      @focus="onFocus"
      @blur="onBlur"
      @keydown="onDown"
      @keyup="onUp"
      @input="!($event as InputEvent).isComposing && takeText()"
      @compositionend="takeText"
    />
    <p v-show="hinting && captured" :id="hintId" class="pointer-events-none absolute inset-x-0 bottom-3 mx-auto w-fit max-w-[90%] rounded-md border border-line bg-raised px-3 py-1.5">
      {{ isAndroid ? t("device.rightClick") : t("desktop.pane.keysHint", { combo: displayCombo(LEAVE_COMBO) }) }}
    </p>
  </div>
</template>

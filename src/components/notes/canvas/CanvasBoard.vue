<script setup lang="ts">
import {
  AlignCenterHorizontal, AlignCenterVertical, AlignEndHorizontal, AlignEndVertical, AlignHorizontalSpaceAround, AlignStartHorizontal, AlignStartVertical, AlignVerticalSpaceAround,
  ArrowRight, ArrowLeftRight, BoxSelect, Cable, CopyPlus, FilePlus, Globe, Image as ImageIcon, ImageOff, Minus, Pencil, Redo2, Scan, SquareArrowOutUpRight, StickyNote, Trash2, Undo2,
} from "@lucide/vue";
import { isAndroid } from "@/lib/platform";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { openUrl } from "@tauri-apps/plugin-opener";
import { computed, nextTick, onBeforeUnmount, onMounted, ref, shallowRef, watch } from "vue";
import { useI18n } from "vue-i18n";
import type { MenuItem } from "@/components/ui/types";
import IconButton from "@/components/ui/IconButton.vue";
import UiContextMenu from "@/components/ui/UiContextMenu.vue";
import UiEmpty from "@/components/ui/UiEmpty.vue";
import UiMenu from "@/components/ui/UiMenu.vue";
import { noteFileAddPath } from "@/ipc/commands";
import type { NoteItemRef } from "@/ipc/bindings/NoteItemRef";
import { copyText, pasteText } from "@/lib/clipboard";
import { displayCombo, isMac } from "@/lib/combo";
import { openItem } from "@/lib/notes/actions";
import { ensureAttachmentsFolder } from "@/lib/notes/attachments-folder";
import { VaultItems, type VaultItem } from "@/lib/notes/canvas/files";
import * as G from "@/lib/notes/canvas/geometry";
import * as M from "@/lib/notes/canvas/model";
import { registerNoteDrop } from "@/lib/notes/drop";
import { useNotes } from "@/stores/notes";
import { useUi } from "@/stores/ui";
import CanvasCard from "./CanvasCard.vue";
import CanvasPicker from "./CanvasPicker.vue";
import CanvasZoom from "./CanvasZoom.vue";

const props = defineProps<{ doc: M.CanvasDoc; canvasId: string; notebookId: string; name: string; visible: boolean; canUndo: boolean; canRedo: boolean }>();
const emit = defineEmits<{ commit: [doc: M.CanvasDoc, merge: string | null]; undo: []; redo: [] }>();
const { t } = useI18n();
const notes = useNotes();
const ui = useUi();

const root = ref<HTMLElement | null>(null);
const world = ref<HTMLElement | null>(null);
const size = { w: 0, h: 0 };

// Viewport. It goes straight to the style: panning must not draw the nodes again.
const view = shallowRef<G.Viewport>({ x: 0, y: 0, zoom: 1 });
/** Region being drawn, larger than the screen; changes only when the screen leaves it. */
const cull = shallowRef<G.Box>({ x: 0, y: 0, width: 0, height: 0 });
const detail = computed(() => view.value.zoom >= 0.35);
const screenBox = (v: G.Viewport): G.Box => ({ x: v.x, y: v.y, width: size.w / v.zoom, height: size.h / v.zoom });
function applyView(force = false) {
  const v = view.value;
  if (world.value && root.value) {
    world.value.style.transform = `scale(${v.zoom}) translate(${-v.x}px, ${-v.y}px)`;
    root.value.style.setProperty("--z", String(v.zoom));
    const step = 20 * v.zoom * (v.zoom < 0.5 ? 5 : 1);
    root.value.style.backgroundSize = `${step}px ${step}px`;
    root.value.style.backgroundPosition = `${-v.x * v.zoom}px ${-v.y * v.zoom}px`;
  }
  const s = screenBox(v);
  if (force || !G.contains(cull.value, s) || cull.value.width > s.width * 4) cull.value = { x: s.x - s.width / 2, y: s.y - s.height / 2, width: s.width * 2, height: s.height * 2 };
}
watch(view, () => applyView());
const zoomBy = (factor: number, sx = size.w / 2, sy = size.h / 2) => (view.value = G.zoomAt(view.value, sx, sy, view.value.zoom * factor));
const zoomReset = () => (view.value = G.zoomAt(view.value, size.w / 2, size.h / 2, 1));
function zoomFit(ids?: ReadonlySet<string>) {
  const box = G.bounds(ids?.size ? props.doc.nodes.filter((n) => ids.has(n.id)) : props.doc.nodes);
  view.value = box ? G.fit(box, size.w, size.h, ids?.size ? 1.5 : 1, 60) : { x: -size.w / 2, y: -size.h / 2, zoom: 1 };
}

// Nodes
/** Positions while dragging; they only enter the document at the end. */
const draft = shallowRef<ReadonlyMap<string, G.Box> | null>(null);
const nodes = computed(() => {
  const d = draft.value;
  return d ? props.doc.nodes.map((n) => (d.has(n.id) ? { ...n, ...d.get(n.id) } : n)) : props.doc.nodes;
});
const byId = computed(() => new Map(nodes.value.map((n) => [n.id, n])));
const original = computed(() => new Map(props.doc.nodes.map((n) => [n.id, n])));
const vault = computed(() => new VaultItems(notes.trees.get(props.notebookId)));
const editing = ref<string | null>(null);
const shown = computed(() => {
  const list = nodes.value.filter((n) => n.id === editing.value || G.intersects(cull.value, n));
  // Groups stay behind; a stable sort keeps the order of the file for the rest.
  return list.sort((a, b) => Number(b.type === "group") - Number(a.type === "group"));
});
const itemOf = (n: M.CanvasNode) => (n.type === "file" && n.file ? vault.value.find(n.file) : null);
const backgroundOf = (n: M.CanvasNode) => (n.type === "group" && n.background ? vault.value.find(n.background) : null);
const shape = (n: M.CanvasNode) => {
  const color = M.canvasColor(n.color);
  return { transform: `translate(${n.x}px, ${n.y}px)`, width: `${n.width}px`, height: `${n.height}px`, "--c": color ?? undefined };
};

// Edges
const edges = computed(() =>
  props.doc.edges.flatMap((e) => {
    const [from, to] = [byId.value.get(e.fromNode), byId.value.get(e.toNode)];
    if (!from || !to) return [];
    const curve = G.edgeCurve(e, from, to);
    if (!G.intersects(cull.value, G.curveBox(curve))) return [];
    const heads = [...((e.toEnd ?? "arrow") === "arrow" ? [G.arrowHead(curve[3], curve[2], 12)] : []), ...(e.fromEnd === "arrow" ? [G.arrowHead(curve[0], curve[1], 12)] : [])];
    return [{ id: e.id, label: e.label, path: G.curvePath(curve), heads: heads.join(""), mid: G.pointOn(curve, 0.5), color: M.canvasColor(e.color) ?? "var(--edge)" }];
  }),
);

// Selection: ids of nodes and edges.
const selected = shallowRef<ReadonlySet<string>>(new Set());
const selNodes = computed(() => nodes.value.filter((n) => selected.value.has(n.id)));
const selEdges = computed(() => props.doc.edges.filter((e) => selected.value.has(e.id)));
const single = computed(() => (selected.value.size === 1 ? (selNodes.value[0] ?? null) : null));
const hover = ref<string | null>(null);
const busy = ref(false);
/** Node that shows the points where a connection starts. */
const anchored = computed(() => (busy.value || editing.value ? null : (byId.value.get(hover.value ?? "") ?? single.value)));
const said = ref("");
const select = (...ids: string[]) => (selected.value = new Set(ids));
watch(() => props.doc, (doc) => {
  // Undoing or an outside change may remove what was selected.
  const known = new Set([...doc.nodes.map((n) => n.id), ...doc.edges.map((e) => e.id)]);
  if ([...selected.value].some((id) => !known.has(id))) selected.value = new Set([...selected.value].filter((id) => known.has(id)));
  if (editing.value && !known.has(editing.value)) editing.value = null;
});

const commit = (doc: M.CanvasDoc, merge: string | null = null) => emit("commit", doc, merge);
const patch = (ids: Iterable<string>, value: Partial<M.CanvasNode>, merge: string | null = null) => commit(M.patchNodes(props.doc, new Map([...ids].map((id) => [id, value]))), merge);
const patchEdge = (ids: Iterable<string>, value: Partial<M.CanvasEdge>) => commit(M.patchEdges(props.doc, new Map([...ids].map((id) => [id, value]))));

// Creation
const middle = () => G.toBoard(view.value, size.w / 2, size.h / 2);
const local = (e: { clientX: number; clientY: number }) => {
  const r = root.value!.getBoundingClientRect();
  return { x: e.clientX - r.left, y: e.clientY - r.top };
};
const boardPoint = (e: { clientX: number; clientY: number }) => {
  const p = local(e);
  return G.toBoard(view.value, p.x, p.y);
};
function place(fields: Partial<M.CanvasNode> & { type: string }, at: G.Point, width: number, height: number): M.CanvasNode {
  const to = (v: number) => Math.round(v / G.GRID) * G.GRID;
  return { id: M.newCanvasId(), ...fields, x: to(at.x - width / 2), y: to(at.y - height / 2), width, height };
}
function add(node: M.CanvasNode, edit = false) {
  commit(M.addItems(props.doc, [node]));
  select(node.id);
  if (edit) void nextTick(() => startEdit(node.id));
  else root.value?.focus();
}
const addCard = (at = middle()) => add(place({ type: "text", text: "" }, at, 250, 60), true);
function fileNode(item: VaultItem, at: G.Point) {
  const small = item.type === "file" && !/^(image|video)\//.test(item.file.mime);
  return place({ type: "file", file: item.path }, at, 400, small ? 100 : item.type === "file" ? 300 : 400);
}
function addFiles(items: VaultItem[], at = middle()) {
  if (!items.length) return;
  const created = items.map((item, i) => fileNode(item, { x: at.x + i * 40, y: at.y + i * 40 }));
  commit(M.addItems(props.doc, created));
  // What was under the pointer may now be covered.
  hover.value = null;
  select(...created.map((n) => n.id));
  root.value?.focus();
}
async function addLink() {
  const at = middle();
  const text = await ui.prompt({ title: t("notes.canvas.linkTitle"), label: t("notes.canvas.linkLabel"), hint: t("notes.canvas.linkHint"), confirmLabel: t("common.add") });
  if (text === null) return;
  const url = M.webUrl(text);
  if (!url) return void ui.toast("error", t("notes.canvas.linkInvalid"), t("notes.canvas.linkHint"));
  add(place({ type: "link", url }, at, 320, 140));
}
function addGroup() {
  const inner = G.bounds(selNodes.value);
  const node: M.CanvasNode = inner
    ? { id: M.newCanvasId(), type: "group", x: inner.x - 20, y: inner.y - 20, width: inner.width + 40, height: inner.height + 40, label: t("notes.canvas.newGroup") }
    : { ...place({ type: "group" }, middle(), 400, 300), label: t("notes.canvas.newGroup") };
  add(node, true);
}

const picking = shallowRef<{ title: string; items: VaultItem[]; pick: (item: VaultItem) => void } | null>(null);
const pickNote = () => (picking.value = { title: t("notes.canvas.pickNote"), items: vault.value.list.filter((i) => i.type === "note" && i.note.id !== props.canvasId), pick: (i) => addFiles([i]) });
const pickMedia = () => (picking.value = { title: t("notes.canvas.pickMedia"), items: vault.value.list.filter((i) => i.type === "file"), pick: (i) => addFiles([i]) });
function pickBackground(id: string) {
  picking.value = { title: t("notes.canvas.pickBackground"), items: vault.value.list.filter((i) => i.type === "file" && i.file.mime.startsWith("image/")), pick: (i) => patch([id], { background: i.path, backgroundStyle: original.value.get(id)?.backgroundStyle ?? "cover" }) };
}
function picked(item: VaultItem) {
  const { pick } = picking.value!;
  picking.value = null;
  pick(item);
  // The dialog gives the focus back to the button; the arrows should move what was added.
  setTimeout(() => root.value?.focus());
}

// Actions on the selection
const label = ref("");
function startEdit(id: string) {
  const node = original.value.get(id);
  const edge = props.doc.edges.find((e) => e.id === id);
  if (node?.type === "file") {
    const item = itemOf(node);
    if (item) open(item, node.subpath);
    return;
  }
  if (node?.type === "link") {
    const url = M.webUrl(node.url ?? "");
    if (url) browse(url);
    return;
  }
  if (!edge && node?.type !== "text" && node?.type !== "group") return;
  select(id);
  label.value = (edge ?? node!).label ?? "";
  if (!detail.value && node?.type === "text") zoomFit(new Set([id]));
  editing.value = id;
}
function endEdit(refocus: boolean) {
  editing.value = null;
  if (refocus) root.value?.focus();
}
function saveLabel(refocus: boolean) {
  const id = editing.value;
  if (!id) return;
  const value = { label: label.value.trim() || undefined };
  if (original.value.has(id)) {
    if (original.value.get(id)!.label !== value.label) patch([id], value);
  } else if (props.doc.edges.find((e) => e.id === id)?.label !== value.label) patchEdge([id], value);
  endEdit(refocus);
}
const cancelLabel = () => endEdit(true);
const vLabelFocus = { mounted: (el: HTMLInputElement) => (el.focus(), el.select()) };
const browse = (url: string) => void openUrl(url).catch(ui.fail);
const refOf = (item: VaultItem): NoteItemRef => (item.type === "note" ? { type: "note", id: item.note.id } : { type: "file", id: item.file.id });
const open = (item: VaultItem, subpath?: string) => void openItem(refOf(item), subpath ? { subpath } : {});

function remove() {
  if (selected.value.size) commit(M.removeItems(props.doc, selected.value));
  root.value?.focus();
}
function insert(list: readonly M.CanvasNode[], links: readonly M.CanvasEdge[], dx: number, dy: number) {
  const copy = M.cloneItems(list, links, dx, dy);
  commit(M.addItems(props.doc, copy.nodes, copy.edges));
  select(...copy.nodes.map((n) => n.id));
  root.value?.focus();
}
/** A group goes with what is inside it. */
const grouped = () => G.withContents(props.doc.nodes, new Set(selNodes.value.map((n) => n.id)));
function duplicate() {
  const ids = grouped();
  if (ids.size) insert(props.doc.nodes.filter((n) => ids.has(n.id)), props.doc.edges, 20, 20);
}
async function copy(cut = false) {
  const ids = grouped();
  if (!ids.size) return;
  try {
    await copyText(M.copyItems(props.doc, ids));
    if (cut) commit(M.removeItems(props.doc, ids));
  } catch (e) {
    ui.fail(e);
  }
}
/** Position of the last pointer over the board, where pasted nodes go. */
let pointer: G.Point | null = null;
async function paste() {
  let text: string;
  try {
    text = await pasteText();
  } catch (e) {
    return ui.fail(e);
  }
  if (!text.trim()) return;
  const at = pointer ? G.toBoard(view.value, pointer.x, pointer.y) : middle();
  const parsed = text.trimStart().startsWith("{") ? M.parseCanvas(text) : null;
  const box = parsed?.ok ? G.bounds(parsed.doc.nodes) : null;
  if (parsed?.ok && box) {
    const to = (v: number) => Math.round(v / G.GRID) * G.GRID;
    return insert(parsed.doc.nodes, parsed.doc.edges, to(at.x - box.width / 2) - box.x, to(at.y - box.height / 2) - box.y);
  }
  const url = M.webUrl(text);
  add(url ? place({ type: "link", url }, at, 320, 140) : place({ type: "text", text }, at, 300, Math.min(400, 60 + text.split("\n").length * 20)));
}
const setColor = (color: string | undefined, merge: string | null = null) => {
  const ids = selected.value;
  const nodePatches = new Map(selNodes.value.filter((n) => ids.has(n.id)).map((n) => [n.id, { color }]));
  commit(M.patchEdges(M.patchNodes(props.doc, nodePatches), new Map(selEdges.value.map((e) => [e.id, { color }]))), merge);
};
const commonColor = computed(() => {
  const all = new Set([...selNodes.value, ...selEdges.value].map((x) => x.color ?? ""));
  return all.size === 1 ? [...all][0] : null;
});
const alignTo = (how: G.Align) => commit(M.patchNodes(props.doc, G.align(selNodes.value, how)));
const ALIGNS = [
  ["left", AlignStartVertical], ["centerX", AlignCenterVertical], ["right", AlignEndVertical], ["top", AlignStartHorizontal], ["centerY", AlignCenterHorizontal], ["bottom", AlignEndHorizontal],
  ["spreadX", AlignHorizontalSpaceAround], ["spreadY", AlignVerticalSpaceAround],
] as const;
const alignItems = computed((): MenuItem[] => ALIGNS.map(([how, icon]) => ({ label: t(`notes.canvas.aligns.${how}`), icon, disabled: how.startsWith("spread") && selNodes.value.length < 3, run: () => alignTo(how) })));
function connect(from: M.CanvasNode, to: M.CanvasNode, fromSide?: M.Side, toSide?: M.Side) {
  const edge: M.CanvasEdge = { id: M.newCanvasId(), fromNode: from.id, fromSide: fromSide ?? G.facingSide(from, G.center(to)), toNode: to.id, toSide: toSide ?? G.facingSide(to, G.center(from)) };
  commit(M.addItems(props.doc, [], [edge]));
  select(edge.id);
}
const DIRECTIONS = [["none", Minus, "none", "none"], ["forward", ArrowRight, undefined, undefined], ["both", ArrowLeftRight, "arrow", undefined]] as const;
const directionItems = computed((): MenuItem[] =>
  DIRECTIONS.map(([key, icon, fromEnd, toEnd]) => ({ label: t(`notes.canvas.directions.${key}`), icon, run: () => patchEdge(selEdges.value.map((e) => e.id), { fromEnd: fromEnd === "none" ? undefined : fromEnd, toEnd }) })),
);
const COLORS = ["", "1", "2", "3", "4", "5", "6"] as const;
const colorName = (c: string) => t(`notes.canvas.colors.${c ? `c${c}` : "none"}`);

const key = (combo: string) => displayCombo(combo);
const DEL = isMac ? "Backspace" : "Delete";
const menu = computed((): MenuItem[] => {
  const n = single.value;
  const has = selected.value.size > 0;
  const item = n ? itemOf(n) : null;
  return [
    ...(item ? [{ label: t("notes.canvas.open"), icon: SquareArrowOutUpRight, run: () => open(item, n!.subpath) }] : []),
    ...(n?.type === "link" && M.webUrl(n.url ?? "") ? [{ label: t("notes.canvas.openBrowser"), icon: Globe, run: () => browse(M.webUrl(n.url!)!) }] : []),
    ...(n?.type === "text" ? [{ label: t("notes.canvas.edit"), icon: Pencil, shortcut: "Enter", run: () => startEdit(n.id) }] : []),
    ...(n?.type === "group" || (selEdges.value.length === 1 && !n) ? [{ label: t("notes.canvas.editLabel"), icon: Pencil, shortcut: "Enter", run: () => startEdit([...selected.value][0]) }] : []),
    ...(n?.type === "group" ? [{ label: t("notes.canvas.background"), icon: ImageIcon, run: () => pickBackground(n.id) }] : []),
    ...(n?.type === "group" && n.background ? [{ label: t("notes.canvas.removeBackground"), icon: ImageOff, run: () => patch([n.id], { background: undefined, backgroundStyle: undefined }) }] : []),
    ...(has && selNodes.value.length ? [
      { label: t("common.duplicate"), shortcut: key("Mod+D"), run: duplicate },
      { label: t("notes.canvas.cut"), shortcut: key("Mod+X"), run: () => void copy(true) },
      { label: t("common.copy"), shortcut: key("Mod+C"), run: () => void copy() },
    ] : []),
    ...(has ? [] : [{ label: t("notes.canvas.addCard"), run: () => addCard(pointer ? G.toBoard(view.value, pointer.x, pointer.y) : undefined) }]),
    { label: t("notes.canvas.paste"), shortcut: key("Mod+V"), run: () => void paste() },
    ...(has ? [{ label: t("notes.canvas.zoomSelection"), shortcut: "Shift+2", run: () => zoomFit(selected.value) }, { separator: true }, { label: t("common.delete"), icon: Trash2, shortcut: DEL, danger: true, run: remove }] : []),
  ];
});

// Pointer
const marquee = shallowRef<G.Box | null>(null);
const guides = shallowRef<G.Guide[]>([]);
/** Connection being drawn. */
const wire = shallowRef<{ from: string; side: M.Side; to: G.Point; over: string | null; overSide: M.Side } | null>(null);
const wirePath = computed(() => {
  const w = wire.value;
  const from = w && byId.value.get(w.from);
  if (!w || !from) return "";
  const over = w.over ? byId.value.get(w.over) : null;
  const end = over ? G.sidePoint(over, w.overSide) : w.to;
  const endSide = over ? w.overSide : G.facingSide({ ...w.to, width: 1, height: 1 }, G.center(from));
  return G.curvePath(G.curveBetween(G.sidePoint(from, w.side), w.side, end, endSide));
});
const space = ref(false);
const panning = ref(false);
let stopGesture: ((cancelled: boolean) => void) | null = null;

/** Follows the pointer from its press to its release, wherever it goes. */
function gesture(e: PointerEvent, move: (e: PointerEvent) => void, end: (moved: boolean, cancelled: boolean, e: PointerEvent | null) => void, threshold = 3) {
  stopGesture?.(true);
  let moved = false;
  let last: PointerEvent | null = null;
  const onMove = (m: PointerEvent) => {
    if (m.pointerId !== e.pointerId) return;
    if (!moved && Math.hypot(m.clientX - e.clientX, m.clientY - e.clientY) < threshold) return;
    moved = true;
    busy.value = true;
    last = m;
    move(m);
  };
  const stop = (cancelled: boolean) => {
    stopGesture = null;
    busy.value = false;
    removeEventListener("pointermove", onMove);
    removeEventListener("pointerup", onUp);
    removeEventListener("pointercancel", onCancel);
    end(moved, cancelled, last);
  };
  const onUp = (u: PointerEvent) => u.pointerId === e.pointerId && stop(false);
  const onCancel = () => stop(true);
  addEventListener("pointermove", onMove);
  addEventListener("pointerup", onUp);
  addEventListener("pointercancel", onCancel);
  stopGesture = stop;
}
const closest = (e: Event, attr: string) => (e.target as Element).closest?.<HTMLElement>(`[data-${attr}]`)?.dataset[attr];

function onDown(e: PointerEvent) {
  const el = e.target as HTMLElement;
  if (el.closest("[data-ui]")) return;
  if (el.closest("[data-editing]") && e.button === 0) return;
  if (editing.value) endEdit(false);
  root.value?.focus({ preventScroll: true });
  const start = view.value;
  if (e.button === 1 || (e.button === 0 && space.value) || (e.pointerType === "touch" && !closest(e, "node"))) {
    e.preventDefault();
    panning.value = true;
    return gesture(e, (m) => (view.value = { ...start, x: start.x - (m.clientX - e.clientX) / start.zoom, y: start.y - (m.clientY - e.clientY) / start.zoom }), () => (panning.value = false), 0);
  }
  const id = closest(e, "node") ?? closest(e, "edge");
  if (e.button === 2) {
    if (!id) selected.value = new Set();
    else if (!selected.value.has(id)) select(id);
    return;
  }
  if (e.button !== 0) return;
  const handle = closest(e, "handle") as G.Handle | undefined;
  if (handle && single.value) return resize(e, single.value.id, handle);
  const side = closest(e, "side") as M.Side | undefined;
  if (side && anchored.value) return drawWire(e, anchored.value.id, side);
  const many = e.shiftKey || (isMac ? e.metaKey : e.ctrlKey);
  if (!id) return drawMarquee(e, many);
  if (many) {
    const next = new Set(selected.value);
    if (!next.delete(id)) next.add(id);
    selected.value = next;
    if (!next.has(id)) return;
  } else if (!selected.value.has(id)) select(id);
  if (original.value.has(id)) moveNodes(e, id, many);
}
const delta = (e: PointerEvent, m: PointerEvent) => ({ dx: (m.clientX - e.clientX) / view.value.zoom, dy: (m.clientY - e.clientY) / view.value.zoom });
function finishDraft(cancelled: boolean) {
  const d = draft.value;
  draft.value = null;
  guides.value = [];
  if (d && !cancelled) commit(M.patchNodes(props.doc, d));
}
function moveNodes(e: PointerEvent, id: string, many: boolean) {
  const ids = grouped();
  const moving = props.doc.nodes.filter((n) => ids.has(n.id));
  const box = G.bounds(moving)!;
  const others = props.doc.nodes.filter((n) => !ids.has(n.id) && G.intersects(cull.value, n));
  gesture(e, (m) => {
    let { dx, dy } = delta(e, m);
    // Alt places freely.
    if (m.altKey) [dx, dy, guides.value] = [Math.round(dx), Math.round(dy), []];
    else {
      const s = G.snapMove({ ...box, x: box.x + dx, y: box.y + dy }, others, 6 / view.value.zoom);
      [dx, dy, guides.value] = [dx + s.dx, dy + s.dy, s.guides];
    }
    draft.value = new Map(moving.map((n) => [n.id, { x: Math.round(n.x + dx), y: Math.round(n.y + dy), width: n.width, height: n.height }]));
  }, (moved, cancelled) => {
    if (moved) finishDraft(cancelled);
    else if (!many) select(id);
  });
}
function resize(e: PointerEvent, id: string, handle: G.Handle) {
  const node = original.value.get(id)!;
  gesture(e, (m) => {
    const { dx, dy } = delta(e, m);
    draft.value = new Map([[id, G.resizeBox(node, handle, dx, dy, !m.altKey)]]);
  }, (_, cancelled) => finishDraft(cancelled));
}
function drawMarquee(e: PointerEvent, keep: boolean) {
  const before = keep ? selected.value : new Set<string>();
  selected.value = before;
  const from = boardPoint(e);
  gesture(e, (m) => {
    marquee.value = G.boxOf(from, boardPoint(m));
    // A group is only chosen whole; otherwise it would be hard to select what is inside.
    const inside = props.doc.nodes.filter((n) => (n.type === "group" ? G.contains(marquee.value!, n) : G.intersects(marquee.value!, n)));
    selected.value = new Set([...before, ...inside.map((n) => n.id)]);
  }, () => (marquee.value = null));
}
function drawWire(e: PointerEvent, from: string, side: M.Side) {
  gesture(e, (m) => {
    const to = boardPoint(m);
    const over = G.nodeAt(props.doc.nodes.filter((n) => n.id !== from), to);
    wire.value = { from, side, to, over: over?.id ?? null, overSide: over ? G.nearestSide(over, to) : "left" };
  }, (moved, cancelled) => {
    const w = wire.value;
    wire.value = null;
    const source = original.value.get(from);
    if (!moved || cancelled || !w || !source) return;
    const over = w.over ? original.value.get(w.over) : null;
    if (over && over.type !== "group") return connect(source, over, side, w.overSide);
    // Dropped on nothing: a new card, already connected.
    const [width, height] = [250, 60];
    const toSide = G.facingSide({ ...w.to, width: 1, height: 1 }, G.center(source));
    const at = { x: w.to.x + (toSide === "left" ? width / 2 : toSide === "right" ? -width / 2 : 0), y: w.to.y + (toSide === "top" ? height / 2 : toSide === "bottom" ? -height / 2 : 0) };
    const node = place({ type: "text", text: "" }, at, width, height);
    commit(M.addItems(props.doc, [node], [{ id: M.newCanvasId(), fromNode: from, fromSide: side, toNode: node.id, toSide }]));
    void nextTick(() => startEdit(node.id));
  });
}
function onHover(e: PointerEvent) {
  pointer = local(e);
  if (busy.value || closest(e, "side")) return;
  hover.value = closest(e, "node") ?? null;
}
function onDouble(e: MouseEvent) {
  const el = e.target as HTMLElement;
  if (el.closest("[data-ui], [data-editing], button, a, input")) return;
  const id = closest(e, "node") ?? closest(e, "edge");
  const node = id ? original.value.get(id) : undefined;
  // Inside a group, the label edits the group and the empty area makes a card.
  if (id && (node?.type !== "group" || closest(e, "caption"))) startEdit(id);
  else addCard(boardPoint(e));
}
function onWheel(e: WheelEvent) {
  const el = e.target as HTMLElement;
  if (el.closest("[data-ui]")) return;
  const scale = e.deltaMode === 1 ? 20 : e.deltaMode === 2 ? size.h : 1;
  const [dx, dy] = e.shiftKey && !e.deltaX ? [e.deltaY * scale, 0] : [e.deltaX * scale, e.deltaY * scale];
  if (!e.ctrlKey && !e.metaKey) {
    // The selected card scrolls while it has where to go.
    const box = el.closest<HTMLElement>("[data-scroll], .cm-scroller");
    const card = el.closest<HTMLElement>("[data-node]")?.dataset.node;
    if (box && card && (selected.value.has(card) || editing.value === card) && box.scrollHeight > box.clientHeight + 1 && (dy < 0 ? box.scrollTop > 0 : box.scrollTop + box.clientHeight < box.scrollHeight - 1)) return;
  }
  e.preventDefault();
  if (e.ctrlKey || e.metaKey) {
    const p = local(e);
    // Trackpads send many small steps and wheels a few large ones.
    zoomBy(Math.exp(-Math.max(-60, Math.min(60, dy)) * 0.006), p.x, p.y);
  } else view.value = { ...view.value, x: view.value.x + dx / view.value.zoom, y: view.value.y + dy / view.value.zoom };
}

// Keyboard
const kindOf = (n: M.CanvasNode) => t(`notes.canvas.kinds.${["text", "file", "link", "group"].includes(n.type) ? n.type : "other"}`);
const textOf = (n: M.CanvasNode | undefined) => (n?.label ?? n?.text ?? n?.file ?? n?.url ?? "").slice(0, 160);
function announce(id: string, at: number, total: number) {
  const n = original.value.get(id);
  const e = props.doc.edges.find((x) => x.id === id);
  if (n) said.value = t("notes.canvas.said", { kind: kindOf(n), text: textOf(n), at, total });
  else if (e) said.value = t("notes.canvas.saidEdge", { from: textOf(original.value.get(e.fromNode)), to: textOf(original.value.get(e.toNode)), text: e.label ?? "" });
}
function reveal(id: string) {
  const edge = props.doc.edges.find((e) => e.id === id);
  const box = G.bounds(props.doc.nodes.filter((n) => n.id === id || n.id === edge?.fromNode || n.id === edge?.toNode));
  if (box && !G.contains(screenBox(view.value), box)) {
    const c = G.center(box);
    view.value = { ...view.value, x: c.x - size.w / view.value.zoom / 2, y: c.y - size.h / view.value.zoom / 2 };
  }
}
/** Goes through nodes and then connections. At the ends the focus leaves the board. */
function step(back: boolean): boolean {
  const order = [...G.readingOrder(props.doc.nodes), ...props.doc.edges.map((e) => e.id)];
  const current = [...selected.value].at(-1);
  const at = current === undefined ? (back ? order.length : -1) : order.indexOf(current);
  const next = order[at + (back ? -1 : 1)];
  if (next === undefined) {
    selected.value = new Set();
    return false;
  }
  select(next);
  announce(next, at + (back ? 0 : 2), order.length);
  reveal(next);
  return true;
}
const ARROWS: Record<string, readonly [number, number]> = { ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, -1], ArrowDown: [0, 1] };
function onArrow(e: KeyboardEvent, [x, y]: readonly [number, number]) {
  const by = e.shiftKey ? 50 : G.GRID;
  if (!selNodes.value.length) return void (view.value = { ...view.value, x: view.value.x + (x * 60) / view.value.zoom, y: view.value.y + (y * 60) / view.value.zoom });
  if (e.altKey) {
    commit(M.patchNodes(props.doc, new Map(selNodes.value.map((n) => [n.id, { width: Math.max(G.MIN_NODE, n.width + x * by), height: Math.max(G.MIN_NODE, n.height + y * by) }]))), "resize");
    return;
  }
  const ids = grouped();
  commit(M.patchNodes(props.doc, new Map(props.doc.nodes.filter((n) => ids.has(n.id)).map((n) => [n.id, { x: n.x + x * by, y: n.y + y * by }]))), "nudge");
}
function onKey(e: KeyboardEvent) {
  if (e.key === "Escape" && stopGesture) {
    e.preventDefault();
    e.stopPropagation();
    return stopGesture(true);
  }
  if (e.target !== root.value || e.isComposing) return;
  const mod = isMac ? e.metaKey : e.ctrlKey;
  const id = selected.value.size === 1 ? [...selected.value][0] : undefined;
  const run = (action: () => unknown) => {
    e.preventDefault();
    e.stopPropagation();
    void action();
  };
  const k = e.key.toLowerCase();
  if (mod && !e.altKey) {
    if (k === "z") return run(() => (e.shiftKey ? emit("redo") : emit("undo")));
    if (e.shiftKey) return;
    if (k === "y") return run(() => emit("redo"));
    if (k === "a") return run(() => {
      selected.value = new Set(props.doc.nodes.map((n) => n.id));
      said.value = t("notes.canvas.selected", { n: selected.value.size });
    });
    if (k === "d") return run(duplicate);
    if (k === "c") return run(() => copy());
    if (k === "x") return run(() => copy(true));
    if (k === "v") return run(paste);
    return;
  }
  if (mod) return;
  const arrow = ARROWS[e.key];
  if (arrow) return run(() => onArrow(e, arrow));
  if (e.altKey) return;
  if (e.key === "Tab") {
    if (step(e.shiftKey)) e.preventDefault();
    return;
  }
  if (e.key === " ") return run(() => (space.value = true));
  if ((e.key === "Enter" || e.key === "F2") && id) return run(() => startEdit(id));
  if (e.key === "Delete" || e.key === "Backspace") return run(remove);
  if (e.key === "Escape" && selected.value.size) return run(() => select());
  if (e.key === "+" || e.key === "=") return run(() => zoomBy(1.25));
  if (e.key === "-") return run(() => zoomBy(1 / 1.25));
  if (e.shiftKey && e.code === "Digit1") return run(() => zoomFit());
  if (e.shiftKey && e.code === "Digit2") return run(() => zoomFit(selected.value));
}
const onKeyUp = (e: KeyboardEvent) => e.key === " " && (space.value = false);

// Drops from the side bar and from the system
/** Files from the computer enter the notebook first; the canvas only stores their path. */
async function addPaths(paths: string[], at: G.Point) {
  try {
    const notebook = notes.notebooks.find((n) => n.id === props.notebookId);
    const meta = notes.noteById.get(props.canvasId);
    if (!notebook || !meta) return;
    const folder = await ensureAttachmentsFolder(notebook, meta);
    const added: string[] = [];
    for (const path of paths) added.push((await noteFileAddPath(props.notebookId, folder?.id ?? null, path)).id);
    await notes.loadTree(props.notebookId);
    addFiles(added.flatMap((id) => vault.value.byRef({ type: "file", id }) ?? []), at);
  } catch (e) {
    ui.fail(e);
  }
}
const off: (() => void)[] = [];
let resized: ResizeObserver | undefined;
let unmounted = false;
onMounted(() => {
  const el = root.value!;
  let first = true;
  resized = new ResizeObserver(() => {
    size.w = el.clientWidth;
    size.h = el.clientHeight;
    if (!size.w) return;
    if (first) zoomFit();
    applyView(first);
    first = false;
  });
  resized.observe(el);
  el.addEventListener("wheel", onWheel, { passive: false });
  off.push(registerNoteDrop(el, { drop: (items, x, y) => addFiles(items.flatMap((i) => vault.value.byRef(i) ?? []).filter((i) => i.type === "file" || i.note.id !== props.canvasId), boardPoint({ clientX: x, clientY: y })) }));
  // Nothing is dragged into the app from another one.
  if (isAndroid) return;
  getCurrentWebview().onDragDropEvent(({ payload }) => {
    if (payload.type !== "drop" || !payload.paths.length || !props.visible) return;
    const { x, y } = payload.position.toLogical(devicePixelRatio);
    const at = document.elementFromPoint(x, y);
    if (at && el.contains(at)) void addPaths(payload.paths, boardPoint({ clientX: x, clientY: y }));
  }).then((stop) => (unmounted ? stop() : off.push(stop)), ui.fail);
});
onBeforeUnmount(() => {
  unmounted = true;
  stopGesture?.(true);
  resized?.disconnect();
  for (const stop of off) stop();
});
// Asked a frame after the tab opens: by then a card may already be receiving text.
defineExpose({ focus: () => editing.value === null && root.value?.focus({ preventScroll: true }) });
</script>
<template>
  <UiContextMenu :items="menu">
    <div
      ref="root"
      class="board relative size-full touch-none overflow-hidden outline-offset-[-2px]"
      :class="panning ? 'cursor-grabbing' : space && 'cursor-grab'"
      role="application"
      tabindex="0"
      :aria-label="$t('notes.canvas.board', { name })"
      :aria-description="$t('notes.canvas.boardHint')"
      @pointerdown="onDown"
      @pointermove="onHover"
      @pointerleave="hover = null; pointer = null"
      @dblclick="onDouble"
      @keydown="onKey"
      @keyup="onKeyUp"
      @blur="space = false"
    >
      <div ref="world" class="absolute left-0 top-0 origin-top-left">
        <div
          v-for="n in shown"
          :key="n.id"
          class="node absolute left-0 top-0"
          :class="[n.type === 'group' ? 'group-node' : 'card', selected.has(n.id) && 'selected', wire?.over === n.id && 'target']"
          :style="shape(n)"
          :data-node="n.id"
          :data-editing="editing === n.id ? '' : undefined"
        >
          <template v-if="n.type === 'group'">
            <input v-if="editing === n.id" v-model="label" v-label-focus class="field caption-input" :aria-label="$t('notes.canvas.label')" @keydown.enter.prevent="saveLabel(true)" @keydown.esc.stop.prevent="cancelLabel" @blur="saveLabel(false)" />
            <span v-else-if="n.label" class="caption" data-caption>{{ n.label }}</span>
          </template>
          <CanvasCard :node="n" :item="itemOf(n)" :background="backgroundOf(n)" :canvas-id="canvasId" :notebook-id="notebookId" :detail="detail" :editing="editing === n.id" @text="patch([n.id], { text: $event }, `text:${n.id}`)" @done="endEdit" @open="itemOf(n) && open(itemOf(n)!, n.subpath)" @browse="browse" />
        </div>
        <svg class="pointer-events-none absolute left-0 top-0 size-px overflow-visible" aria-hidden="true">
          <g v-for="e in edges" :key="e.id" :data-edge="e.id" :class="selected.has(e.id) && 'edge-on'">
            <path :d="e.path" class="edge-hit" />
            <path :d="e.path" class="edge" :style="{ stroke: e.color }" />
            <path v-if="e.heads" :d="e.heads" :style="{ fill: e.color }" />
          </g>
        </svg>
        <svg v-if="wirePath || guides.length" class="over pointer-events-none absolute left-0 top-0 size-px overflow-visible" aria-hidden="true">
          <path v-if="wirePath" :d="wirePath" class="edge" style="stroke: var(--accent)" />
          <line v-for="(g, i) in guides" :key="i" class="guide" :x1="g.axis === 'x' ? g.at : g.from" :x2="g.axis === 'x' ? g.at : g.to" :y1="g.axis === 'x' ? g.from : g.at" :y2="g.axis === 'x' ? g.to : g.at" />
        </svg>
        <template v-for="e in edges" :key="e.id">
          <div v-if="editing === e.id || (e.label && detail)" class="edge-label" :class="selected.has(e.id) && 'text-accent'" :style="{ left: `${e.mid.x}px`, top: `${e.mid.y}px` }" :data-edge="e.id" :data-editing="editing === e.id ? '' : undefined">
            <input v-if="editing === e.id" v-model="label" v-label-focus class="field w-44!" :aria-label="$t('notes.canvas.label')" @keydown.enter.prevent="saveLabel(true)" @keydown.esc.stop.prevent="cancelLabel" @blur="saveLabel(false)" />
            <template v-else>{{ e.label }}</template>
          </div>
        </template>
        <div v-if="anchored" class="over pointer-events-none absolute left-0 top-0" :style="shape(anchored)" :data-node="anchored.id">
          <i v-for="s in M.SIDES" :key="s" class="dot" :class="s" :data-side="s" />
        </div>
        <div v-if="single && !editing" class="over pointer-events-none absolute left-0 top-0" :style="shape(single)">
          <i v-for="h in G.HANDLES" :key="h" class="handle" :class="h" :style="{ cursor: `${h}-resize` }" :data-handle="h" />
        </div>
        <div v-if="marquee" class="marquee absolute left-0 top-0" :style="{ transform: `translate(${marquee.x}px, ${marquee.y}px)`, width: `${marquee.width}px`, height: `${marquee.height}px` }" />
      </div>

      <UiEmpty v-if="!doc.nodes.length" class="pointer-events-none absolute inset-x-0 top-1/4" :title="$t('notes.canvas.empty')" :body="$t('notes.canvas.emptyBody')" />

      <div v-if="selected.size && !editing" data-ui role="toolbar" :aria-label="$t('notes.canvas.selection')" class="absolute left-1/2 top-2 flex max-w-[calc(100%-16px)] -translate-x-1/2 flex-wrap items-center gap-0.5 rounded-lg border border-line bg-raised p-1">
        <button v-for="c in COLORS" :key="c" type="button" class="grid size-6 place-items-center rounded-sm border-2" :class="commonColor === c ? 'border-text' : 'border-transparent'" :aria-pressed="commonColor === c" :aria-label="colorName(c)" :title="colorName(c)" @click="setColor(c || undefined)">
          <span class="size-3.5 rounded-[2px]" :class="!c && 'border border-edge'" :style="c ? { background: M.PRESETS[c] } : undefined" />
        </button>
        <label class="grid size-6 place-items-center rounded-sm border-2 focus-within:outline-2 focus-within:outline-accent" :class="commonColor?.startsWith('#') ? 'border-text' : 'border-transparent'" :title="$t('notes.canvas.colors.custom')">
          <input type="color" class="custom-color size-3.5" :value="commonColor?.length === 7 ? commonColor : '#808080'" :aria-label="$t('notes.canvas.colors.custom')" @input="setColor(($event.target as HTMLInputElement).value, 'color')" />
        </label>
        <span class="mx-1 h-4 w-px bg-line" />
        <UiMenu v-if="selNodes.length > 1" :items="alignItems"><IconButton :icon="AlignStartVertical" :label="$t('notes.canvas.align')" /></UiMenu>
        <IconButton v-if="selNodes.length === 2" :icon="Cable" :label="$t('notes.canvas.connect')" @click="connect(selNodes[0], selNodes[1])" />
        <UiMenu v-if="selEdges.length" :items="directionItems"><IconButton :icon="ArrowRight" :label="$t('notes.canvas.direction')" /></UiMenu>
        <IconButton v-if="single && itemOf(single)" :icon="SquareArrowOutUpRight" :label="$t('notes.canvas.open')" combo="Enter" @click="startEdit(single.id)" />
        <IconButton v-else-if="single?.type === 'text' || single?.type === 'group' || (selected.size === 1 && selEdges.length)" :icon="Pencil" :label="$t(single?.type === 'text' ? 'notes.canvas.edit' : 'notes.canvas.editLabel')" combo="Enter" @click="startEdit([...selected][0])" />
        <IconButton v-if="single?.type === 'group'" :icon="ImageIcon" :label="$t('notes.canvas.background')" @click="pickBackground(single.id)" />
        <IconButton v-if="selNodes.length" :icon="CopyPlus" :label="$t('common.duplicate')" :combo="key('Mod+D')" @click="duplicate" />
        <IconButton :icon="Scan" :label="$t('notes.canvas.zoomSelection')" combo="Shift+2" @click="zoomFit(selected)" />
        <IconButton :icon="Trash2" :label="$t('common.delete')" :combo="DEL" @click="remove" />
      </div>

      <div data-ui class="pointer-events-none absolute inset-x-2 bottom-2 flex flex-wrap items-center justify-center gap-2 *:pointer-events-auto">
        <div role="toolbar" :aria-label="$t('notes.canvas.tools')" class="flex items-center gap-0.5 rounded-lg border border-line bg-raised p-1">
          <IconButton :icon="StickyNote" :label="$t('notes.canvas.addCard')" @click="addCard()" />
          <IconButton :icon="FilePlus" :label="$t('notes.canvas.addNote')" @click="pickNote" />
          <IconButton :icon="ImageIcon" :label="$t('notes.canvas.addMedia')" @click="pickMedia" />
          <IconButton :icon="Globe" :label="$t('notes.canvas.addLink')" @click="addLink" />
          <IconButton :icon="BoxSelect" :label="$t('notes.canvas.addGroup')" @click="addGroup" />
          <span class="mx-1 h-4 w-px bg-line" />
          <IconButton :icon="Undo2" :label="$t('notes.canvas.undo')" :combo="key('Mod+Z')" :disabled="!canUndo" @click="emit('undo')" />
          <IconButton :icon="Redo2" :label="$t('notes.canvas.redo')" :combo="key('Mod+Shift+Z')" :disabled="!canRedo" @click="emit('redo')" />
        </div>
        <CanvasZoom :zoom="() => view.zoom" @by="zoomBy" @reset="zoomReset" @fit="zoomFit()" />
      </div>
      <p class="sr-only" aria-live="polite">{{ said }}</p>
    </div>
  </UiContextMenu>
  <CanvasPicker v-if="picking" :title="picking.title" :items="picking.items" @pick="picked" @close="picking = null" />
</template>
<style scoped>
.board {
  --z: 1;
  background-image: radial-gradient(var(--line) 1px, transparent 1px);
}
.node {
  --c: var(--edge);
}
/* Groups, connections, cards and then what belongs to the selection. */
.card {
  z-index: 1;
  overflow: hidden;
  border: 1px solid var(--c, var(--line));
  border-radius: 8px;
  background: color-mix(in srgb, var(--c) 6%, var(--raised));
  contain: strict;
}
.group-node {
  border: 1px solid var(--c);
  border-radius: 8px;
  background: color-mix(in srgb, var(--c) 7%, transparent);
}
.selected,
.target {
  outline: calc(2px / min(1, var(--z))) solid var(--accent);
}
.caption,
.caption-input {
  position: absolute;
  bottom: calc(100% + 4px);
  left: 0;
  max-width: 100%;
  font-size: calc(13px / min(1, var(--z)));
  line-height: 1.4;
}
.caption {
  overflow: hidden;
  padding: 0 4px;
  color: var(--text);
  font-weight: 600;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.caption-input {
  width: calc(220px / min(1, var(--z)));
  max-width: none;
  height: calc(28px / min(1, var(--z)));
}
.edge,
.edge-hit {
  fill: none;
  stroke-width: calc(2px / min(1, var(--z)));
}
.edge-hit {
  pointer-events: stroke;
  stroke: transparent;
  stroke-width: calc(14px / var(--z));
}
.edge-on .edge {
  stroke-width: calc(4px / min(1, var(--z)));
}
.edge-on .edge-hit {
  stroke: var(--accent-soft);
  stroke-width: calc(10px / min(1, var(--z)));
}
.over,
.edge-label,
.marquee {
  z-index: 2;
}
.edge-label {
  position: absolute;
  width: max-content;
  max-width: 260px;
  padding: 1px 6px;
  border-radius: 3px;
  background: var(--bg);
  overflow-wrap: anywhere;
  text-align: center;
  transform: translate(-50%, -50%);
}
.guide {
  stroke: var(--accent);
  stroke-width: calc(1px / var(--z));
}
.marquee {
  border: calc(1px / var(--z)) solid var(--accent);
  background: color-mix(in srgb, var(--accent) 12%, transparent);
}
.dot,
.handle {
  position: absolute;
  pointer-events: auto;
  --s: calc(12px / var(--z));
  width: var(--s);
  height: var(--s);
}
.dot {
  z-index: 1;
  border: calc(2px / var(--z)) solid var(--accent);
  border-radius: 50%;
  background: var(--raised);
  cursor: crosshair;
}
.dot:hover {
  background: var(--accent);
}
.dot.top,
.dot.bottom {
  left: calc(50% - var(--s) / 2);
}
.dot.left,
.dot.right {
  top: calc(50% - var(--s) / 2);
}
.dot.top {
  top: calc(var(--s) / -2);
}
.dot.bottom {
  bottom: calc(var(--s) / -2);
}
.dot.left {
  left: calc(var(--s) / -2);
}
.dot.right {
  right: calc(var(--s) / -2);
}
.handle.n,
.handle.s {
  left: 0;
  width: 100%;
}
.handle.e,
.handle.w {
  top: 0;
  height: 100%;
}
.handle.n,
.handle.ne,
.handle.nw {
  top: calc(var(--s) / -2);
}
.handle.s,
.handle.se,
.handle.sw {
  bottom: calc(var(--s) / -2);
}
.handle.e,
.handle.ne,
.handle.se {
  right: calc(var(--s) / -2);
}
.handle.w,
.handle.nw,
.handle.sw {
  left: calc(var(--s) / -2);
}
.custom-color {
  padding: 0;
  border: 0;
  border-radius: 50%;
  appearance: none;
  background: none;
  outline: none;
}
.custom-color::-webkit-color-swatch-wrapper {
  padding: 0;
}
.custom-color::-webkit-color-swatch {
  border: 1px solid var(--edge);
  border-radius: 50%;
}
</style>

<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, shallowRef, useId, watch } from "vue";
import { useI18n } from "vue-i18n";
import type { MenuItem } from "@/components/ui/types";
import { isAndroid, isTouch } from "@/lib/platform";
import UiContextMenu from "@/components/ui/UiContextMenu.vue";
import type { ResultColumn } from "@/ipc/bindings/ResultColumn";
import { copyText } from "@/lib/clipboard";
import { displayCombo, isMac } from "@/lib/combo";
import { buildView, isNumeric, toJsonText, toTsv, type Cell, type FilterSpec, type Row, type SortSpec } from "@/lib/grid/data";
import type { PendingEdits } from "@/lib/grid/edits";
import { Geometry, HEAD_H, ROW_H } from "@/lib/grid/geometry";
import { usePrefs } from "@/stores/prefs";
import { useUi } from "@/stores/ui";

const props = defineProps<{
  columns: ResultColumn[];
  /** Raw array, without reactivity: `count` tells that rows arrived. */
  rows: Row[];
  count: number;
  hasMore: boolean;
  filter: FilterSpec | null;
  /** `null` = read-only. */
  edits: PendingEdits | null;
  /** Changes when `edits` is altered from outside (discard, insert). */
  editVersion: number;
  label: string;
}>();
const emit = defineEmits<{ more: []; edited: []; shown: [n: number] }>();
const { t } = useI18n();
const prefs = usePrefs();
const ui = useUi();
const uid = useId();

const root = ref<HTMLElement | null>(null);
const scroller = ref<HTMLElement | null>(null);
const canvas = ref<HTMLCanvasElement | null>(null);
const FONT = '12px "JetBrains Mono", ui-monospace, Consolas, monospace';
const geo = new Geometry();
const size = ref({ w: 0, h: 0 });
const sort = ref<SortSpec | null>(null);
const widths = ref<number[]>([]);
let charW = 7.2;
let ctx: CanvasRenderingContext2D | null = null;
let frame = 0;

const kinds = computed(() => props.columns.map((c) => c.kind));
const view = shallowRef<Uint32Array | null>(null);
const baseCount = computed(() => (view.value ? view.value.length : props.count));
const insertCount = computed(() => (props.editVersion >= 0 ? (props.edits?.inserts.length ?? 0) : 0));
const total = computed(() => baseCount.value + insertCount.value);

/** Displayed row -> data row; a negative one identifies a pending insert. */
const dataRow = (r: number) => (r >= baseCount.value ? -1 - (r - baseCount.value) : view.value ? view.value[r] : r);
function cellAt(r: number, c: number): Cell | undefined {
  const d = dataRow(r);
  if (d < 0) return props.edits?.inserts[-1 - d]?.[c];
  const changed = props.edits?.updates.get(d);
  return changed?.has(c) ? changed.get(c)! : props.rows[d]?.[c];
}

// Selection: anchor and focus, in display indices.
const sel = ref({ ar: 0, ac: 0, fr: 0, fc: 0 });
const range = computed(() => {
  const s = sel.value;
  return { r0: Math.min(s.ar, s.fr), r1: Math.max(s.ar, s.fr), c0: Math.min(s.ac, s.fc), c1: Math.max(s.ac, s.fc) };
});

let palette = { bg: "", text: "", muted: "", faint: "", line: "", head: "", accent: "", soft: "", danger: "", dangerSoft: "", hover: "" };
function readPalette() {
  const css = getComputedStyle(document.documentElement);
  const v = (name: string) => css.getPropertyValue(name).trim();
  palette = { bg: v("--bg"), text: v("--text"), muted: v("--muted"), faint: v("--faint"), line: v("--line"), head: v("--panel"), accent: v("--accent"), soft: v("--accent-soft"), danger: v("--danger"), dangerSoft: v("--danger-soft"), hover: v("--hover") };
}

/** Draws on the next frame, only once. Without changes there is no frame at all. */
function invalidate() {
  frame ||= requestAnimationFrame(draw);
}
function fitText(text: string, width: number): string {
  const max = Math.floor(width / charW);
  // Cut before cleaning: cells may have megabytes.
  const s = text.length > max + 1 ? `${text.slice(0, Math.max(0, max - 1))}…` : text;
  return /[\r\n\t]/.test(s) ? s.replace(/\r\n|[\r\n]/g, "↵").replaceAll("\t", " ") : s;
}
function draw() {
  frame = 0;
  const el = scroller.value;
  if (!ctx || !el || !geo.viewW) return;
  const left = el.scrollLeft;
  const top = geo.toReal(el.scrollTop);
  const { viewW: W, viewH: H, gutter: G } = geo;
  const [r0, r1] = geo.rowRange(top);
  const [c0, c1] = geo.colRange(left);
  const yOf = (r: number) => HEAD_H + r * ROW_H - top;
  const xOf = (c: number) => G + geo.offsets[c] - left;
  const edits = props.edits;
  const s = range.value;
  const base = baseCount.value;

  ctx.fillStyle = palette.bg;
  ctx.fillRect(0, 0, W, H);
  ctx.font = FONT;
  ctx.textBaseline = "middle";

  const right = xOf(props.columns.length);
  for (let r = r0; r <= r1; r++) {
    const d = dataRow(r);
    if (d < 0 || edits?.deletes.has(d)) {
      ctx.fillStyle = d < 0 ? palette.hover : palette.dangerSoft;
      ctx.fillRect(G, yOf(r), Math.min(W, right) - G, ROW_H);
    }
  }
  if (total.value && s.r1 >= r0 && s.r0 <= r1) {
    const x = Math.max(G, xOf(s.c0));
    const y = yOf(Math.max(r0, s.r0));
    ctx.fillStyle = palette.soft;
    ctx.fillRect(x, y, xOf(s.c1 + 1) - x, yOf(Math.min(r1, s.r1) + 1) - y);
  }

  for (let c = c0; c <= c1; c++) {
    const x = xOf(c);
    const w = geo.widths[c];
    const numeric = isNumeric(kinds.value[c]);
    ctx.save();
    ctx.beginPath();
    ctx.rect(Math.max(G, x), HEAD_H, Math.min(W, x + w) - Math.max(G, x), H - HEAD_H);
    ctx.clip();
    ctx.textAlign = numeric ? "right" : "left";
    const tx = numeric ? x + w - 8 : x + 8;
    for (let r = r0; r <= r1; r++) {
      const y = yOf(r);
      const d = dataRow(r);
      if (d >= 0 && edits?.updates.get(d)?.has(c)) {
        ctx.fillStyle = palette.accent;
        ctx.fillRect(x + 1, y + 3, 2, ROW_H - 6);
      }
      const value = cellAt(r, c);
      const empty = value === null || value === undefined;
      ctx.fillStyle = empty ? palette.faint : d >= 0 && edits?.deletes.has(d) ? palette.danger : palette.text;
      ctx.fillText(value === null ? "NULL" : value === undefined ? t("grid.default") : fitText(value, w - 14), tx, y + ROW_H / 2 + 0.5);
      if (d >= 0 && edits?.deletes.has(d)) ctx.fillRect(x + 6, y + ROW_H / 2, w - 12, 1);
    }
    ctx.restore();
  }
  ctx.fillStyle = palette.line;
  for (let r = r0; r <= r1; r++) ctx.fillRect(0, yOf(r + 1) - 1, Math.min(W, right), 1);
  for (let c = c0; c <= c1; c++) if (xOf(c + 1) > G) ctx.fillRect(xOf(c + 1) - 1, 0, 1, Math.min(H, yOf(r1 + 1)));

  // Active cell.
  const f = sel.value;
  if (total.value && f.fr >= r0 && f.fr <= r1) {
    ctx.save();
    ctx.beginPath();
    ctx.rect(G, HEAD_H, W - G, H - HEAD_H);
    ctx.clip();
    ctx.strokeStyle = palette.accent;
    ctx.lineWidth = focused.value ? 2 : 1;
    ctx.strokeRect(xOf(f.fc), yOf(f.fr), geo.widths[f.fc] - 1, ROW_H - 1);
    ctx.restore();
  }

  // Gutter with the row number.
  ctx.fillStyle = palette.head;
  ctx.fillRect(0, HEAD_H, G, H - HEAD_H);
  ctx.textAlign = "right";
  for (let r = r0; r <= r1; r++) {
    ctx.fillStyle = r >= s.r0 && r <= s.r1 ? palette.text : palette.faint;
    ctx.fillText(r >= base ? "+" : String(r + 1), G - 9, yOf(r) + ROW_H / 2 + 0.5);
  }
  // Header.
  ctx.fillStyle = palette.head;
  ctx.fillRect(0, 0, W, HEAD_H);
  ctx.textAlign = "left";
  for (let c = c0; c <= c1; c++) {
    const x = xOf(c);
    const w = geo.widths[c];
    ctx.save();
    ctx.beginPath();
    ctx.rect(Math.max(G, x), 0, x + w - Math.max(G, x), HEAD_H);
    ctx.clip();
    const sorted = sort.value?.column === c ? sort.value : null;
    ctx.fillStyle = sorted ? palette.accent : palette.text;
    ctx.font = `600 ${FONT}`;
    const name = fitText(props.columns[c].name, w - (sorted ? 28 : 16));
    ctx.fillText(name, x + 8, HEAD_H / 2 + 0.5);
    ctx.font = FONT;
    const nameW = name.length * charW;
    if (!sorted && nameW + 24 < w) {
      ctx.fillStyle = palette.faint;
      ctx.fillText(fitText(props.columns[c].dbType.toLowerCase(), w - nameW - 24), x + 16 + nameW, HEAD_H / 2 + 0.5);
    }
    if (sorted) {
      const ax = x + w - 14;
      const ay = HEAD_H / 2;
      const k = sorted.desc ? 1 : -1;
      ctx.beginPath();
      ctx.moveTo(ax - 4, ay - 2 * k);
      ctx.lineTo(ax + 4, ay - 2 * k);
      ctx.lineTo(ax, ay + 3 * k);
      ctx.fill();
    }
    ctx.restore();
    ctx.fillStyle = palette.line;
    ctx.fillRect(x + w - 1, 0, 1, HEAD_H);
  }
  ctx.fillStyle = palette.line;
  ctx.fillRect(0, HEAD_H - 1, W, 1);
  ctx.fillStyle = palette.head;
  ctx.fillRect(0, 0, G, HEAD_H - 1);
  ctx.fillStyle = palette.line;
  ctx.fillRect(G - 1, 0, 1, H);

  scheduleMirror();
  // With an active filter, fetching pages automatically would scan the whole table.
  if (props.hasMore && !props.filter && r1 >= base - 60 && wanted !== props.count) {
    wanted = props.count;
    emit("more");
  }
}
/** Count for which the next page was already requested. */
let wanted = -1;

// Accessible mirror: the visible window in DOM, updated only when scrolling stops.
interface MirrorRow {
  index: number;
  cells: { col: number; text: string; selected: boolean }[];
}
const mirror = shallowRef<{ cols: number[]; rows: MirrorRow[] }>({ cols: [], rows: [] });
let mirrorTimer: ReturnType<typeof setTimeout> | undefined;
function scheduleMirror() {
  clearTimeout(mirrorTimer);
  mirrorTimer = setTimeout(() => {
    const el = scroller.value;
    if (!el) return;
    const [r0, r1] = geo.rowRange(geo.toReal(el.scrollTop));
    const [c0, c1] = geo.colRange(el.scrollLeft);
    const cols = Array.from({ length: Math.max(0, c1 - c0 + 1) }, (_, i) => c0 + i);
    const s = range.value;
    const rows: MirrorRow[] = [];
    for (let r = r0; r <= r1; r++) {
      rows.push({ index: r, cells: cols.map((c) => ({ col: c, text: (cellAt(r, c) ?? "NULL").slice(0, 200), selected: r >= s.r0 && r <= s.r1 && c >= s.c0 && c <= s.c1 })) });
    }
    mirror.value = { cols, rows };
  }, 120);
}
const activeId = computed(() => {
  const { fr, fc } = sel.value;
  return mirror.value.cols.includes(fc) && mirror.value.rows.some((r) => r.index === fr) ? `${uid}-${fr}-${fc}` : undefined;
});

function layout() {
  const el = scroller.value;
  const cv = canvas.value;
  if (!el || !cv) return;
  geo.viewW = el.clientWidth;
  geo.viewH = el.clientHeight;
  geo.setRows(total.value, charW);
  geo.setColumns(widths.value);
  size.value = { w: geo.contentW, h: geo.scrollH };
  const dpr = devicePixelRatio || 1;
  const w = Math.round(geo.viewW * dpr);
  const h = Math.round(geo.viewH * dpr);
  if (cv.width !== w || cv.height !== h) {
    cv.width = w;
    cv.height = h;
    cv.style.width = `${geo.viewW}px`;
    cv.style.height = `${geo.viewH}px`;
  }
  ctx?.setTransform(dpr, 0, 0, dpr, 0, 0);
  invalidate();
}
function autoWidth(c: number): number {
  const { name, dbType } = props.columns[c];
  let longest = name.length + Math.min(12, dbType.length) + 3;
  const n = Math.min(props.rows.length, 60);
  for (let r = 0; r < n; r++) longest = Math.max(longest, Math.min(48, props.rows[r][c]?.length ?? 4));
  return Math.min(360, Math.max(64, Math.ceil(longest * charW) + 20));
}
function setWidth(c: number, w: number) {
  widths.value = widths.value.map((x, i) => (i === c ? Math.min(1200, Math.max(40, w)) : x));
  layout();
}
function rebuild() {
  view.value = buildView(props.rows, kinds.value, sort.value, props.filter);
  clamp();
  layout();
  emit("shown", baseCount.value);
}
function clamp() {
  const r = Math.max(0, total.value - 1);
  const c = Math.max(0, props.columns.length - 1);
  const s = sel.value;
  sel.value = { ar: Math.min(s.ar, r), fr: Math.min(s.fr, r), ac: Math.min(s.ac, c), fc: Math.min(s.fc, c) };
}
let sized = false;
function sizeColumns() {
  widths.value = props.columns.map((_, c) => autoWidth(c));
  sized = props.rows.length > 0;
}
watch(() => props.columns, () => {
  sort.value = null;
  sel.value = { ar: 0, ac: 0, fr: 0, fc: 0 };
  wanted = -1;
  sizeColumns();
  rebuild();
});
watch(() => props.count, () => {
  if (!sized) sizeColumns();
  if (props.count < wanted) wanted = -1;
  rebuild();
});
watch([sort, () => props.filter], rebuild, { deep: true });
watch([() => props.editVersion, () => props.hasMore], () => {
  clamp();
  layout();
});
watch(() => prefs.theme, async () => {
  await nextTick();
  readPalette();
  invalidate();
});
watch(sel, invalidate);

function reveal(r: number, c: number) {
  const el = scroller.value;
  if (!el) return;
  const top = geo.toReal(el.scrollTop);
  const page = geo.viewH - HEAD_H;
  if (r * ROW_H < top) el.scrollTop = geo.toScroll(r * ROW_H);
  else if ((r + 1) * ROW_H > top + page) el.scrollTop = geo.toScroll((r + 1) * ROW_H - page);
  const x = geo.offsets[c];
  const w = geo.viewW - geo.gutter;
  if (x < el.scrollLeft) el.scrollLeft = x;
  else if (x + geo.widths[c] > el.scrollLeft + w) el.scrollLeft = Math.min(x, x + geo.widths[c] - w);
}
function moveTo(r: number, c: number, extend: boolean) {
  if (!total.value) return;
  r = Math.max(0, Math.min(total.value - 1, r));
  c = Math.max(0, Math.min(props.columns.length - 1, c));
  sel.value = extend ? { ...sel.value, fr: r, fc: c } : { ar: r, ac: c, fr: r, fc: c };
  reveal(r, c);
}
function toggleSort(c: number) {
  const now = sort.value;
  sort.value = now?.column !== c ? { column: c, desc: false } : now.desc ? null : { column: c, desc: true };
}

const focused = ref(false);
const cursorStyle = ref("default");
const at = (e: MouseEvent) => {
  const box = root.value!.getBoundingClientRect();
  const el = scroller.value!;
  const x = e.clientX - box.left;
  const y = e.clientY - box.top;
  return { x, y, inside: x < geo.viewW && y < geo.viewH, ...geo.hit(x, y, el.scrollLeft, geo.toReal(el.scrollTop)) };
};
/** A finger scrolls when it moves, so it only chooses on lifting; holding it opens the menu. */
function onTap(e: MouseEvent) {
  if (!isTouch(e)) return;
  const p = at(e);
  if (!p.inside) return;
  if (p.area === "head" && p.col >= 0 && p.col < props.columns.length) return toggleSort(p.col);
  if (p.row >= 0 && p.row < total.value && p.col < props.columns.length) selectAt(p, false);
}
function onHold(e: MouseEvent) {
  const p = at(e);
  if (isAndroid && p.inside && p.row >= 0 && p.row < total.value && p.col < props.columns.length) selectAt(p, false);
}
function onDown(e: PointerEvent) {
  const p = at(e);
  if (!p.inside) return;
  if (editing.value) commit();
  root.value?.focus();
  if (isTouch(e)) return;
  if (e.button !== 0) {
    const s = range.value;
    const inside = p.row >= s.r0 && p.row <= s.r1 && ((p.col >= s.c0 && p.col <= s.c1) || p.area === "gutter");
    if (p.row >= 0 && p.row < total.value && !inside) selectAt(p, false);
    return;
  }
  e.preventDefault();
  if (p.area === "resize") return resizeColumn(e, p.col);
  if (p.area === "head") {
    if (p.col === -1) selectAll();
    else if (p.col < props.columns.length) toggleSort(p.col);
    return;
  }
  if (p.row >= total.value || p.col >= props.columns.length) return;
  selectAt(p, e.shiftKey);
  track(e, (m) => {
    const q = at(m);
    const row = q.y < HEAD_H ? sel.value.fr - 1 : q.y > geo.viewH ? sel.value.fr + 1 : q.row;
    const c = p.area === "gutter" ? props.columns.length - 1 : q.col;
    moveTo(row, c, true);
  });
}
function selectAt(p: { row: number; col: number; area: string }, extend: boolean) {
  if (p.area === "gutter") sel.value = { ar: extend ? sel.value.ar : p.row, ac: 0, fr: p.row, fc: props.columns.length - 1 };
  else moveTo(p.row, Math.min(p.col, props.columns.length - 1), extend);
}
const selectAll = () => (sel.value = { ar: 0, ac: 0, fr: Math.max(0, total.value - 1), fc: props.columns.length - 1 });
function track(e: PointerEvent, move: (m: PointerEvent) => void) {
  const el = root.value!;
  el.setPointerCapture(e.pointerId);
  el.addEventListener("pointermove", move);
  el.addEventListener("lostpointercapture", () => el.removeEventListener("pointermove", move), { once: true });
}
function resizeColumn(e: PointerEvent, c: number) {
  const from = e.clientX - geo.widths[c];
  track(e, (m) => setWidth(c, m.clientX - from));
}
function onMove(e: PointerEvent) {
  if (e.buttons) return;
  cursorStyle.value = at(e).area === "resize" ? "col-resize" : "default";
}
function onDouble(e: MouseEvent) {
  const p = at(e);
  if (p.area === "resize") setWidth(p.col, autoWidth(p.col));
  else if (p.area === "cell" && p.row < total.value && p.col < props.columns.length) void startEdit();
}

// Editing and reading the full value.
const editing = ref<{ row: number; col: number; text: string; style: Record<string, string>; readOnly: boolean } | null>(null);
const editor = ref<HTMLTextAreaElement | null>(null);
const canEdit = (r: number, c: number) => props.edits !== null && kinds.value[c] !== "binary" && !(dataRow(r) >= 0 && props.edits.deletes.has(dataRow(r)));
async function startEdit(initial?: string) {
  const { fr, fc } = sel.value;
  if (!total.value) return;
  reveal(fr, fc);
  const readOnly = !canEdit(fr, fc);
  if (readOnly && initial !== undefined) return;
  const value = cellAt(fr, fc) ?? "";
  const el = scroller.value!;
  const long = value.length > 60 || value.includes("\n");
  const x = geo.gutter + geo.offsets[fc] - el.scrollLeft;
  const y = HEAD_H + fr * ROW_H - geo.toReal(el.scrollTop);
  const w = Math.min(geo.viewW - 8, Math.max(geo.widths[fc], long ? 420 : 140));
  const h = long ? Math.min(180, geo.viewH - HEAD_H) : ROW_H;
  editing.value = {
    row: fr,
    col: fc,
    text: initial ?? value,
    readOnly,
    style: { left: `${Math.max(0, Math.min(x, geo.viewW - w))}px`, top: `${Math.max(HEAD_H, Math.min(y, geo.viewH - h))}px`, width: `${w}px`, height: `${h}px` },
  };
  await nextTick();
  editor.value?.focus();
  if (initial === undefined) editor.value?.select();
}
function put(r: number, c: number, value: Cell) {
  if (!props.edits || !canEdit(r, c)) return;
  const d = dataRow(r);
  // `PendingEdits` is the model shared with the tab, not a value to copy.
  // eslint-disable-next-line vue/no-mutating-props
  if (d < 0) props.edits.inserts[-1 - d][c] = value;
  else props.edits.set(props.rows, d, c, value);
}
function commit() {
  const e = editing.value;
  editing.value = null;
  if (!e || e.readOnly) return;
  // Leaving without changes does not turn NULL into an empty string.
  if (e.text !== (cellAt(e.row, e.col) ?? "")) {
    put(e.row, e.col, e.text);
    emit("edited");
    invalidate();
  }
}
function onEditorKey(e: KeyboardEvent) {
  e.stopPropagation();
  if (e.key === "Escape") editing.value = null;
  else if (e.key === "Enter" && !e.altKey && !e.shiftKey) {
    commit();
    moveTo(sel.value.fr + 1, sel.value.fc, false);
  } else if (e.key === "Tab") {
    commit();
    moveTo(sel.value.fr, sel.value.fc + (e.shiftKey ? -1 : 1), false);
  } else if (e.key === "Enter" && e.altKey && editor.value) editor.value.setRangeText("\n", editor.value.selectionStart, editor.value.selectionEnd, "end");
  else return;
  e.preventDefault();
  if (editor.value && editing.value && e.altKey) editing.value.text = editor.value.value;
  else root.value?.focus();
}
function eachSelected(fn: (r: number, c: number) => void) {
  const s = range.value;
  for (let r = s.r0; r <= s.r1; r++) for (let c = s.c0; c <= s.c1; c++) fn(r, c);
}
function setNull() {
  if (!props.edits) return;
  eachSelected((r, c) => put(r, c, null));
  emit("edited");
  invalidate();
}
function revertCells() {
  eachSelected((r, c) => {
    const d = dataRow(r);
    if (d >= 0) props.edits?.revert(d, c);
  });
  emit("edited");
  invalidate();
}
function toggleDelete() {
  const { edits } = props;
  if (!edits) return;
  const s = range.value;
  const rows: number[] = [];
  for (let r = s.r0; r <= s.r1; r++) rows.push(dataRow(r));
  // Backwards: removing an insert shifts the following ones.
  for (const d of rows.reverse()) if (d < 0) edits.inserts.splice(-1 - d, 1); else edits.toggleDelete(d);
  emit("edited");
  invalidate();
}

function selection() {
  const s = range.value;
  const cols = props.columns.slice(s.c0, s.c1 + 1);
  const rows: Row[] = [];
  for (let r = s.r0; r <= s.r1; r++) rows.push(cols.map((_, i) => cellAt(r, s.c0 + i) ?? null));
  return { cols, rows };
}
function copy(format: "tsv" | "headers" | "json") {
  if (!total.value) return;
  const { cols, rows } = selection();
  const names = cols.map((c) => c.name);
  const text = format === "json" ? toJsonText(rows, names, cols.map((c) => c.kind)) : toTsv(rows, format === "headers" ? names : undefined);
  copyText(text).catch(ui.fail);
}
const menu = computed<MenuItem[]>(() => [
  { label: t("common.copy"), shortcut: displayCombo("Mod+C"), run: () => copy("tsv") },
  { label: t("grid.copyHeaders"), shortcut: displayCombo("Mod+Shift+C"), run: () => copy("headers") },
  { label: t("grid.copyJson"), run: () => copy("json") },
  { separator: true },
  { label: t(props.edits ? "grid.edit" : "grid.view"), shortcut: "Enter", run: () => setTimeout(() => void startEdit(), 0) },
  ...(props.edits
    ? [
        { label: t("grid.setNull"), run: setNull },
        { label: t("grid.revert"), run: revertCells },
        { label: t("grid.toggleDelete"), shortcut: "Del", danger: true, run: toggleDelete },
      ]
    : []),
]);

function onKey(e: KeyboardEvent) {
  if (editing.value) return;
  const { fr, fc } = sel.value;
  const mod = isMac ? e.metaKey : e.ctrlKey;
  const page = Math.max(1, Math.floor((geo.viewH - HEAD_H) / ROW_H) - 1);
  const lastR = total.value - 1;
  const lastC = props.columns.length - 1;
  const moves: Record<string, [number, number]> = {
    ArrowUp: [mod ? 0 : fr - 1, fc],
    ArrowDown: [mod ? lastR : fr + 1, fc],
    ArrowLeft: [fr, mod ? 0 : fc - 1],
    ArrowRight: [fr, mod ? lastC : fc + 1],
    PageUp: [fr - page, fc],
    PageDown: [fr + page, fc],
    Home: [mod ? 0 : fr, 0],
    End: [mod ? lastR : fr, lastC],
  };
  const move = moves[e.key];
  const key = e.key.toLowerCase();
  if (e.altKey && (e.key === "ArrowLeft" || e.key === "ArrowRight")) setWidth(fc, geo.widths[fc] + (e.key === "ArrowLeft" ? -16 : 16));
  else if (e.altKey && (e.key === "ArrowUp" || e.key === "ArrowDown")) toggleSort(fc);
  else if (move && !e.altKey) moveTo(move[0], move[1], e.shiftKey);
  else if (mod && key === "a") selectAll();
  else if (mod && key === "c") copy(e.shiftKey ? "headers" : "tsv");
  else if (e.key === "Enter" || e.key === "F2") void startEdit();
  else if (e.key === "Delete" && props.edits) toggleDelete();
  else if (props.edits && e.key.length === 1 && !mod && !e.altKey) void startEdit(e.key);
  else return;
  e.preventDefault();
  e.stopPropagation();
}

function onScroll() {
  if (editing.value) commit();
  invalidate();
}
let observer: ResizeObserver | undefined;
let dprQuery: MediaQueryList | undefined;
function watchDpr() {
  dprQuery?.removeEventListener("change", onDpr);
  dprQuery = matchMedia(`(resolution: ${devicePixelRatio}dppx)`);
  dprQuery.addEventListener("change", onDpr);
}
function onDpr() {
  layout();
  watchDpr();
}
onMounted(async () => {
  ctx = canvas.value!.getContext("2d", { alpha: false });
  readPalette();
  await document.fonts.load(FONT).catch(() => []);
  if (!ctx || !scroller.value) return;
  ctx.font = FONT;
  charW = ctx.measureText("0000000000").width / 10;
  observer = new ResizeObserver(layout);
  observer.observe(scroller.value);
  watchDpr();
  sizeColumns();
  rebuild();
});
onBeforeUnmount(() => {
  observer?.disconnect();
  dprQuery?.removeEventListener("change", onDpr);
  cancelAnimationFrame(frame);
  clearTimeout(mirrorTimer);
});
defineExpose({
  focus: () => root.value?.focus(),
  /** Takes the selection to a newly created insert. */
  goToLast: async () => {
    await nextTick();
    moveTo(total.value - 1, 0, false);
    root.value?.focus();
  },
});
</script>
<template>
  <UiContextMenu :items="menu">
    <div
      ref="root"
      role="grid"
      tabindex="0"
      class="relative h-full overflow-hidden outline-none"
      :aria-label="label"
      :aria-rowcount="total + 1"
      :aria-colcount="columns.length"
      :aria-readonly="!edits"
      aria-multiselectable="true"
      :aria-activedescendant="activeId"
      :style="{ cursor: cursorStyle }"
      @pointerdown="onDown"
      @pointermove="onMove"
      @click="onTap"
      @contextmenu.capture="onHold"
      @dblclick="onDouble"
      @keydown="onKey"
      @focus="((focused = true), invalidate())"
      @blur="((focused = false), invalidate())"
    >
      <canvas ref="canvas" class="absolute left-0 top-0" aria-hidden="true" />
      <div ref="scroller" tabindex="-1" class="absolute inset-0 overflow-auto" @scroll.passive="onScroll"><div :style="{ width: `${size.w}px`, height: `${size.h}px` }" /></div>
      <div class="sr-only" role="rowgroup">
        <div role="row" aria-rowindex="1"><span v-for="c in mirror.cols" :key="c" role="columnheader" :aria-colindex="c + 1" :aria-sort="sort?.column === c ? (sort.desc ? 'descending' : 'ascending') : 'none'">{{ columns[c]?.name }}</span></div>
        <div v-for="r in mirror.rows" :key="r.index" role="row" :aria-rowindex="r.index + 2"><span v-for="c in r.cells" :id="`${uid}-${r.index}-${c.col}`" :key="c.col" role="gridcell" :aria-colindex="c.col + 1" :aria-selected="c.selected">{{ c.text }}</span></div>
      </div>
      <textarea
        v-if="editing"
        ref="editor"
        v-model="editing.text"
        :readonly="editing.readOnly"
        :aria-label="columns[editing.col]?.name"
        spellcheck="false"
        class="absolute z-10 resize-none border-2 border-accent bg-raised px-1.5 py-0.5 font-mono text-xs leading-[17px] outline-none"
        :style="editing.style"
        @keydown="onEditorKey"
        @blur="commit"
        @pointerdown.stop
        @dblclick.stop
        @contextmenu.stop
      />
    </div>
  </UiContextMenu>
</template>

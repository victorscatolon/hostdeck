<script setup lang="ts" generic="T extends ApiParam">
import { GripVertical, List, TextCursorInput, X } from "@lucide/vue";
import { computed, nextTick, ref } from "vue";
import { useI18n } from "vue-i18n";
import UiCheck from "@/components/ui/UiCheck.vue";
import type { ApiParam } from "@/ipc/bindings/ApiParam";
import type { ApiVisibleVariable } from "@/ipc/bindings/ApiVisibleVariable";
import { fromBulk, pastedRows, toBulk } from "@/lib/api/bulk";
import VarInput from "./VarInput.vue";

const model = defineModel<T[]>({ required: true });
const props = defineProps<{
  label: string;
  make: () => T;
  variables?: ApiVisibleVariable[];
  names?: string[];
  valuesOf?: (key: string) => string[];
  /** The names come from somewhere else, such as the address: only values and descriptions change. */
  fixed?: boolean;
  /** Why it cannot be edited as text now. */
  noBulk?: string;
}>();
defineSlots<{ value(p: { row: T; index: number; update: (patch: Partial<T>) => void }): unknown; before(): unknown; type(p: { row: T; index: number; update: (patch: Partial<T>) => void }): unknown }>();
const { t } = useI18n();
const box = ref<HTMLElement | null>(null);
/** One more row, always empty, to write in. */
const rows = computed<T[]>(() => (props.fixed ? model.value : [...model.value, props.make()]));
const real = (i: number) => i < model.value.length;

function update(i: number, patch: Partial<T>) {
  const next = [...model.value];
  if (real(i)) next[i] = { ...next[i], ...patch };
  else next.push({ ...props.make(), ...patch });
  model.value = next;
}
const focusCell = async (i: number, column: string) => {
  await nextTick();
  box.value?.querySelector<HTMLElement>(`[data-row="${i}"] [data-cell="${column}"] :is(input, button)`)?.focus();
};
function remove(i: number) {
  model.value = model.value.filter((_, at) => at !== i);
  void focusCell(Math.min(i, rows.value.length - 1), "key");
}
function move(from: number, to: number) {
  if (!real(from) || !real(to) || from === to) return;
  const next = [...model.value];
  next.splice(to, 0, ...next.splice(from, 1));
  model.value = next;
}
function onRowKey(e: KeyboardEvent, i: number) {
  if (!e.altKey || (e.key !== "ArrowUp" && e.key !== "ArrowDown") || props.fixed) return;
  e.preventDefault();
  const to = i + (e.key === "ArrowUp" ? -1 : 1);
  const column = (e.target as HTMLElement).closest<HTMLElement>("[data-cell]")?.dataset.cell ?? "key";
  if (!real(i) || !real(to)) return;
  move(i, to);
  void focusCell(to, column);
}
function paste(e: ClipboardEvent, i: number) {
  const found = props.fixed ? null : pastedRows(e.clipboardData?.getData("text/plain") ?? "");
  if (!found) return;
  e.preventDefault();
  const next = [...model.value];
  const empty = real(i) && !next[i].key && !next[i].value;
  next.splice(empty ? i : i + 1, empty ? 1 : 0, ...found.map((r) => ({ ...props.make(), ...r })));
  model.value = next;
}

// Dragging, with pointer events (ADR 0053)
const dragging = ref<number | null>(null);
function drag(e: PointerEvent, i: number) {
  if (e.button !== 0) return;
  const handle = e.currentTarget as HTMLElement;
  handle.setPointerCapture(e.pointerId);
  dragging.value = i;
  const over = (m: PointerEvent) => {
    const list = [...(box.value?.querySelectorAll<HTMLElement>("[data-row]") ?? [])];
    const at = list.findIndex((el) => m.clientY < el.getBoundingClientRect().bottom);
    const to = Math.min(at < 0 ? model.value.length - 1 : at, model.value.length - 1);
    if (dragging.value === null || to === dragging.value) return;
    move(dragging.value, to);
    dragging.value = to;
  };
  // The rows keep their places in the DOM, so the captured handle stays.
  handle.addEventListener("pointermove", over);
  handle.addEventListener("lostpointercapture", () => {
    handle.removeEventListener("pointermove", over);
    dragging.value = null;
  }, { once: true });
}

// As text
const bulk = ref<string | null>(null);
function toggleBulk() {
  bulk.value = bulk.value === null ? toBulk(model.value) : null;
}
function onBulk(text: string) {
  bulk.value = text;
  model.value = fromBulk(text, model.value, props.make);
}
const COLUMNS = computed(() => (props.fixed ? "minmax(90px,1fr) minmax(120px,2fr)" : "20px 28px minmax(90px,1fr) minmax(120px,2fr)"));
</script>
<template>
  <div ref="box" class="@container">
    <div class="flex h-7 items-center gap-2 pl-3 pr-1.5">
      <h3 class="min-w-0 flex-1 truncate text-xs font-semibold text-muted">{{ label }}</h3>
      <slot name="before" />
      <button v-if="!fixed" type="button" class="btn btn-quiet h-[22px]! px-2! text-xs text-muted" :disabled="!!noBulk && bulk === null" :title="noBulk" :aria-pressed="bulk !== null" @click="toggleBulk">
        <component :is="bulk === null ? TextCursorInput : List" :size="12" aria-hidden="true" />{{ t(bulk === null ? "api.pane.table.bulk" : "api.pane.table.rows") }}
      </button>
    </div>
    <div v-if="bulk !== null" class="px-3 pb-3">
      <textarea :value="bulk" class="field font-mono text-xs leading-relaxed" :rows="Math.min(16, Math.max(6, bulk.split('\n').length + 1))" spellcheck="false" autocomplete="off" :aria-label="label" :placeholder="t('api.pane.table.bulkHint')" @input="onBulk(($event.target as HTMLTextAreaElement).value)" />
      <p class="mt-1 text-xs text-faint">{{ t("api.pane.table.bulkHelp") }}</p>
    </div>
    <div v-else role="table" :aria-label="label" class="border-y border-line">
      <div role="row" class="sr-only"><span v-if="!fixed" role="columnheader">{{ t("api.pane.table.enabled") }}</span><span v-for="c in (['key', 'value', 'description'] as const)" :key="c" role="columnheader">{{ t(`api.pane.table.${c}`) }}</span></div>
      <div
        v-for="(row, i) in rows"
        :key="i"
        role="row"
        :data-row="i"
        class="group grid h-[29px] items-stretch border-line [&:not(:last-child)]:border-b @[560px]:[grid-template-columns:var(--wide)]!"
        :class="[!row.enabled && 'opacity-60', dragging === i && 'bg-accent-soft']"
        :style="{ gridTemplateColumns: `${COLUMNS} 28px`, '--wide': `${COLUMNS} minmax(80px,1.2fr) 28px` }"
        @keydown="onRowKey($event, i)"
      >
        <template v-if="!fixed">
          <span role="cell" class="grid place-items-center"><button v-if="real(i) && model.length > 1" type="button" tabindex="-1" class="grid h-full w-5 cursor-grab touch-none place-items-center text-faint opacity-0 group-hover:opacity-100" :aria-label="t('api.pane.table.move')" :title="t('api.pane.table.moveHint')" @pointerdown.prevent="drag($event, i)"><GripVertical :size="12" aria-hidden="true" /></button></span>
          <span role="cell" data-cell="enabled" class="grid place-items-center"><UiCheck v-if="real(i)" :model-value="row.enabled" :aria-label="t('api.pane.table.enable', { name: row.key || i + 1 })" @update:model-value="update(i, { enabled: $event === true } as Partial<T>)" /></span>
        </template>
        <span role="cell" data-cell="key" class="min-w-0" :class="!fixed && 'border-l border-line'">
          <span v-if="fixed" class="flex h-full items-center truncate px-3 font-mono text-xs">{{ row.key }}</span>
          <VarInput v-else bare :model-value="row.key" :variables="variables" :suggestions="names" :label="`${t('api.pane.table.key')} ${i + 1}`" :placeholder="real(i) ? undefined : t('api.pane.table.key')" @update:model-value="update(i, { key: $event } as Partial<T>)" @paste="paste($event, i)" />
        </span>
        <span role="cell" data-cell="value" class="flex min-w-0 border-l border-line">
          <slot v-if="real(i)" name="type" :row="row" :index="i" :update="(patch) => update(i, patch)" />
          <slot name="value" :row="row" :index="i" :update="(patch) => update(i, patch)">
            <VarInput bare class="flex-1" :model-value="row.value" :variables="variables" :suggestions="valuesOf?.(row.key)" :label="t('api.pane.table.valueOf', { name: row.key || i + 1 })" :placeholder="real(i) ? undefined : t('api.pane.table.value')" @update:model-value="update(i, { value: $event } as Partial<T>)" />
          </slot>
        </span>
        <span role="cell" data-cell="description" class="hidden min-w-0 border-l border-line @[560px]:block"><input :value="row.description" type="text" :class="row.enabled && 'text-muted'" class="h-full w-full bg-transparent px-2 text-xs focus-visible:-outline-offset-2" :aria-label="t('api.pane.table.descriptionOf', { name: row.key || i + 1 })" :placeholder="real(i) ? undefined : t('api.pane.table.description')" @input="update(i, { description: ($event.target as HTMLInputElement).value } as Partial<T>)" /></span>
        <span role="cell" class="grid place-items-center"><button v-if="real(i) && !fixed" type="button" class="icon-btn size-[22px]! opacity-0 focus-visible:opacity-100 group-hover:opacity-100" :aria-label="t('common.removeItem', { name: row.key || i + 1 })" :title="t('common.delete')" @click="remove(i)"><X :size="12" aria-hidden="true" /></button></span>
      </div>
    </div>
  </div>
</template>

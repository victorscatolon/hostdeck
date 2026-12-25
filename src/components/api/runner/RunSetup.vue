<script setup lang="ts">
import { open } from "@tauri-apps/plugin-dialog";
import { GripVertical, ListChecks, X } from "@lucide/vue";
import { computed, onBeforeUnmount, ref } from "vue";
import { useI18n } from "vue-i18n";
import IconButton from "@/components/ui/IconButton.vue";
import UiCheck from "@/components/ui/UiCheck.vue";
import UiEmpty from "@/components/ui/UiEmpty.vue";
import UiField from "@/components/ui/UiField.vue";
import UiSelect from "@/components/ui/UiSelect.vue";
import { moveRow, type RunRow } from "@/lib/api/collections/run";
import { methodClass, methodLabel } from "@/lib/api/method";
import { baseName } from "@/lib/paths";
import { useApi } from "@/stores/api";
import { LIMITS, type RunForm } from "./form";
/** What to run and how. */
const props = defineProps<{ collectionId: string; busy: boolean }>();
const rows = defineModel<RunRow[]>("rows", { required: true });
const form = defineModel<RunForm>("form", { required: true });
defineEmits<{ start: [] }>();
const { t } = useI18n();
const api = useApi();
const on = computed(() => rows.value.filter((r) => r.on).length);
const all = computed(() => (on.value === 0 ? false : on.value === rows.value.length ? true : "indeterminate"));
const environments = computed(() => [{ value: "", label: t("api.shell.environment.none") }, ...api.environmentsOf(props.collectionId).map((e) => ({ value: e.id, label: e.name }))]);
const set = (patch: Partial<RunForm>) => (form.value = { ...form.value, ...patch });
const number = (e: Event) => (e.target as HTMLInputElement).valueAsNumber;
const bad = (key: keyof typeof LIMITS) => {
  const [min, max] = LIMITS[key];
  const n = form.value[key];
  return Number.isInteger(n) && n >= min && n <= max ? null : t("api.shell.runner.numberInvalid", { min, max });
};
const invalid = computed(() => !!(bad("iterations") || bad("delayMs")));
async function pickData() {
  const path = await open({ multiple: false, filters: [{ name: "CSV, JSON", extensions: ["csv", "json"] }] });
  if (path) set({ dataPath: path });
}

// Order. Pointer events: WebView2 blocks the native drag.
const list = ref<HTMLElement | null>(null);
const moving = ref<string | null>(null);
let stop: (() => void) | undefined;
function grab(e: PointerEvent, id: string) {
  if (e.button !== 0) return;
  stop?.();
  moving.value = id;
  const move = (m: PointerEvent) => {
    const els = [...(list.value?.children ?? [])];
    const to = els.findIndex((el) => m.clientY < el.getBoundingClientRect().bottom);
    rows.value = moveRow(rows.value, rows.value.findIndex((r) => r.id === id), to < 0 ? els.length - 1 : to);
  };
  stop = () => {
    moving.value = null;
    removeEventListener("pointermove", move);
    removeEventListener("pointerup", end);
    removeEventListener("pointercancel", end);
    stop = undefined;
  };
  const end = () => stop?.();
  addEventListener("pointermove", move);
  addEventListener("pointerup", end);
  addEventListener("pointercancel", end);
}
onBeforeUnmount(() => stop?.());
function byKey(e: KeyboardEvent, from: number) {
  const step = e.key === "ArrowUp" ? -1 : e.key === "ArrowDown" ? 1 : 0;
  if (!step) return;
  e.preventDefault();
  const el = e.currentTarget as HTMLElement;
  rows.value = moveRow(rows.value, from, from + step);
  requestAnimationFrame(() => el.focus());
}
</script>
<template>
  <form class="@container h-full" @submit.prevent="on && !invalid && $emit('start')">
    <div class="flex h-full flex-col overflow-y-auto @2xl:flex-row @2xl:overflow-hidden">
      <section class="flex min-w-0 flex-col @2xl:min-h-0 @2xl:flex-1 @2xl:border-r @2xl:border-line">
        <header class="flex h-9 shrink-0 items-center gap-2 border-b border-line px-3">
          <UiCheck v-if="rows.length" :model-value="all" :aria-label="t('common.selectAll')" @update:model-value="rows = rows.map((r) => ({ ...r, on: all !== true }))" />
          <h2 class="font-semibold">{{ t("api.shell.runner.requests") }}</h2>
          <span class="text-xs tabular-nums text-muted">{{ t("api.shell.runner.progress", { done: on, total: rows.length }) }}</span>
        </header>
        <UiEmpty v-if="!rows.length" :icon="ListChecks" small :title="t('api.shell.runner.empty')" :body="t('api.shell.runner.emptyBody')" />
        <template v-else>
          <ul ref="list" class="@2xl:min-h-0 @2xl:flex-1 @2xl:overflow-y-auto">
            <li v-for="(r, i) in rows" :key="r.id" class="flex h-7 items-center gap-2 pl-3 pr-1.5" :class="moving === r.id ? 'bg-accent-soft' : 'hover:bg-hover'">
              <UiCheck :model-value="r.on" :aria-label="t('api.shell.runner.choose', { name: r.request.name })" @update:model-value="rows = rows.map((x) => (x.id === r.id ? { ...x, on: $event === true } : x))" />
              <span class="w-10 shrink-0 font-mono text-2xs font-semibold" :class="methodClass(r.request.method)">{{ methodLabel(r.request.method) }}</span>
              <span class="min-w-0 truncate" :class="!r.on && 'text-muted'" :title="r.request.name">{{ r.request.name }}</span>
              <span class="min-w-0 flex-1 truncate text-xs text-faint">{{ r.folder }}</span>
              <button type="button" class="icon-btn size-6! cursor-grab touch-none text-faint" :aria-label="t('api.shell.runner.handle', { name: r.request.name })" @pointerdown.prevent="grab($event, r.id)" @keydown="byKey($event, i)"><GripVertical :size="14" aria-hidden="true" /></button>
            </li>
          </ul>
          <p class="shrink-0 px-3 py-2 text-xs text-faint">{{ t("api.shell.runner.requestsHint") }}</p>
        </template>
      </section>
      <section class="flex shrink-0 flex-col gap-4 px-4 py-3 @2xl:w-[300px] @2xl:overflow-y-auto" :aria-label="t('api.shell.runner.options')">
        <UiField v-slot="{ id }" :label="t('env.label')"><UiSelect :id="id" :model-value="form.environmentId ?? ''" :options="environments" @update:model-value="set({ environmentId: $event || null })" /></UiField>
        <div class="grid grid-cols-2 gap-3">
          <UiField v-slot="{ id, invalid: wrong, describedby }" :label="t('api.shell.runner.iterations')" :error="bad('iterations')"><input :id="id" :value="form.iterations" type="number" :min="LIMITS.iterations[0]" :max="LIMITS.iterations[1]" class="field tabular-nums" :aria-invalid="wrong" :aria-describedby="describedby" @input="set({ iterations: number($event) })" /></UiField>
          <UiField v-slot="{ id, invalid: wrong, describedby }" :label="t('api.shell.runner.delay')" :error="bad('delayMs')"><input :id="id" :value="form.delayMs" type="number" :min="LIMITS.delayMs[0]" :max="LIMITS.delayMs[1]" step="100" class="field tabular-nums" :aria-invalid="wrong" :aria-describedby="describedby" @input="set({ delayMs: number($event) })" /></UiField>
        </div>
        <UiField v-slot="{ id }" :label="t('api.shell.runner.dataFile')" optional :hint="t('api.shell.runner.dataHint')">
          <div class="flex items-center gap-1">
            <button :id="id" type="button" class="btn min-w-0" :title="form.dataPath ?? undefined" @click="pickData"><span class="truncate" :class="form.dataPath && 'font-mono text-xs'">{{ form.dataPath ? baseName(form.dataPath) : t("api.shell.export.chooseFile") }}</span></button>
            <IconButton v-if="form.dataPath" :icon="X" :size="14" :label="t('api.shell.runner.clearData')" @click="set({ dataPath: null })" />
          </div>
        </UiField>
        <div class="flex flex-col items-start gap-2">
          <UiCheck :model-value="form.stopOnFailure" :label="t('api.shell.runner.stopOnFailure')" @update:model-value="set({ stopOnFailure: $event === true })" />
          <UiCheck :model-value="form.keepVariables" :label="t('api.shell.runner.keepVariables')" @update:model-value="set({ keepVariables: $event === true })" />
        </div>
        <button type="submit" class="btn btn-primary self-start" :disabled="busy || !on || invalid">{{ t("api.shell.runner.start", { n: on }, on) }}</button>
      </section>
    </div>
  </form>
</template>

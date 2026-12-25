<script setup lang="ts">
import { computed, nextTick, ref, useId } from "vue";
import { useI18n } from "vue-i18n";
import type { ApiVisibleVariable } from "@/ipc/bindings/ApiVisibleVariable";
import { includes } from "@/lib/fuzzy";
import { originText, valueText } from "@/lib/api/variable-text";
import { findVariable, insertVariable, matchVariables, variableAt, variablePieces } from "@/lib/api/variables";
import { useEntities } from "@/stores/entities";

defineOptions({ inheritAttrs: false });
const model = defineModel<string>({ required: true });
const props = defineProps<{
  variables?: ApiVisibleVariable[];
  /** Other texts to offer, such as the names of the headers. */
  suggestions?: string[];
  label?: string;
  placeholder?: string;
  /** Hidden while typing, unless it has variables. */
  secret?: boolean;
  /** No outline, for the cells of a table. */
  bare?: boolean;
  disabled?: boolean;
  invalid?: boolean;
  id?: string;
}>();
const emit = defineEmits<{ enter: []; paste: [e: ClipboardEvent] }>();
const { t } = useI18n();
const entities = useEntities();
const input = ref<HTMLInputElement | null>(null);
const marks = ref<HTMLElement | null>(null);
const listId = useId();

const keys = computed(() => new Set(entities.lists.credential.map((c) => c.name)));
const pieces = computed(() => variablePieces(model.value));
const lookUp = (name: string) => findVariable(name, props.variables ?? [], keys.value);
/** The dynamic ones always exist: an empty list has not arrived yet. */
const missing = (name: string) => !!props.variables?.length && !lookUp(name);
const masked = computed(() => props.secret && !model.value.includes("{{"));
const align = () => marks.value && input.value && (marks.value.scrollLeft = input.value.scrollLeft);

// Completion
interface Option {
  text: string;
  detail: string;
  origin: string;
  variable: boolean;
}
const open = ref(false);
const index = ref(-1);
const cursor = ref(0);
const place = ref({ left: 0, top: 0, width: 0 });
const spot = computed(() => (props.variables ? variableAt(model.value, cursor.value) : null));
const options = computed<Option[]>(() => {
  if (spot.value) return matchVariables(props.variables ?? [], spot.value.query).map((v) => ({ text: v.key, detail: valueText(v), origin: originText(v), variable: true }));
  const typed = model.value;
  return (props.suggestions ?? []).filter((s) => s !== typed && includes(s, typed)).slice(0, 40).map((text) => ({ text, detail: "", origin: "", variable: false }));
});
const shown = computed(() => open.value && options.value.length > 0);
function measure() {
  const r = input.value?.getBoundingClientRect();
  if (!r) return;
  // Without room below, it goes above.
  const height = Math.min(260, options.value.length * 27 + 10);
  const below = r.bottom + 4 + height <= innerHeight;
  place.value = { left: Math.max(8, Math.min(r.left, innerWidth - 328)), top: below ? r.bottom + 4 : Math.max(8, r.top - 4 - height), width: Math.max(240, Math.min(r.width, 420)) };
}
function read(ask = false) {
  cursor.value = input.value?.selectionStart ?? model.value.length;
  tip.value = null;
  open.value = ask || !!spot.value;
  index.value = spot.value ? 0 : -1;
  if (open.value) measure();
}
async function onInput(e: Event) {
  model.value = (e.target as HTMLInputElement).value;
  // The parent may answer with another text.
  await nextTick();
  read(!!model.value && !!props.suggestions?.length);
  align();
}
async function pick(o: Option) {
  if (!o.variable || !spot.value) {
    model.value = o.text;
    cursor.value = o.text.length;
  } else {
    const next = insertVariable(model.value, spot.value, o.text);
    model.value = next.text;
    cursor.value = next.cursor;
  }
  open.value = false;
  await nextTick();
  input.value?.focus();
  input.value?.setSelectionRange(cursor.value, cursor.value);
  align();
}
async function move(step: number) {
  const n = options.value.length;
  index.value = (Math.max(index.value, step > 0 ? -1 : 0) + step + n) % n;
  await nextTick();
  document.getElementById(`${listId}-${index.value}`)?.scrollIntoView({ block: "nearest" });
}
function onKey(e: KeyboardEvent) {
  if (e.key === " " && e.ctrlKey) {
    e.preventDefault();
    return read(true);
  }
  if (shown.value) {
    const chosen = options.value[index.value] as Option | undefined;
    if (e.key === "ArrowDown" || e.key === "ArrowUp") void move(e.key === "ArrowDown" ? 1 : -1);
    else if (e.key === "Escape") open.value = false;
    else if ((e.key === "Enter" || e.key === "Tab") && chosen && !e.ctrlKey && !e.metaKey && !e.shiftKey) void pick(chosen);
    else return;
    e.preventDefault();
    e.stopPropagation();
    return;
  }
  if (e.key === "ArrowDown" && !e.altKey && props.suggestions?.length && !model.value) {
    e.preventDefault();
    read(true);
  } else if (e.key === "Enter" && !e.ctrlKey && !e.metaKey) emit("enter");
}

// Value of the variable under the pointer
const tip = ref<{ value: string; origin: string; missing: boolean; left: number; top: number } | null>(null);
function onMove(e: PointerEvent) {
  if (open.value || masked.value) return;
  const hit = [...(marks.value?.querySelectorAll<HTMLElement>("[data-variable]") ?? [])].find((el) => {
    const r = el.getBoundingClientRect();
    return e.clientX >= r.left && e.clientX <= r.right;
  });
  if (!hit) return void (tip.value = null);
  const name = hit.dataset.variable!;
  const found = lookUp(name);
  const r = hit.getBoundingClientRect();
  tip.value = {
    value: found ? valueText(found) : t("api.pane.variable.missing", { name }),
    origin: found ? originText(found) : t("api.pane.variable.missingHint"),
    missing: !found,
    left: Math.max(8, Math.min(r.left, innerWidth - 328)),
    top: r.bottom + 6,
  };
}
defineExpose({ focus: () => input.value?.focus(), select: () => input.value?.select(), input });
</script>
<template>
  <div
    class="relative min-w-0 overflow-hidden font-mono text-xs"
    :class="bare ? 'h-full focus-within:outline-2 focus-within:-outline-offset-2 focus-within:outline-accent' : 'field p-0! focus-within:outline-2 focus-within:-outline-offset-1 focus-within:outline-accent'"
    :aria-invalid="invalid"
    v-bind="$attrs"
    @pointermove="onMove"
    @pointerleave="tip = null"
  >
    <div v-if="!masked" ref="marks" aria-hidden="true" class="pointer-events-none absolute inset-0 flex items-center overflow-hidden whitespace-pre px-2 text-transparent"><span class="shrink-0"><template v-for="(p, i) in pieces" :key="i"><span v-if="p.variable" :data-variable="p.variable" class="rounded-sm py-0.5" :class="missing(p.variable) ? 'bg-danger-soft underline decoration-danger decoration-wavy underline-offset-2' : 'bg-accent-soft'">{{ p.text }}</span><template v-else>{{ p.text }}</template></template></span></div>
    <input
      :id="id"
      ref="input"
      :value="model"
      :type="masked ? 'password' : 'text'"
      class="relative h-full w-full bg-transparent px-2 outline-none placeholder:font-sans disabled:text-muted"
      :role="variables || suggestions ? 'combobox' : undefined"
      :aria-expanded="variables || suggestions ? shown : undefined"
      :aria-autocomplete="variables || suggestions ? 'list' : undefined"
      :aria-controls="shown ? listId : undefined"
      :aria-activedescendant="shown && index >= 0 ? `${listId}-${index}` : undefined"
      :aria-label="label"
      :aria-invalid="invalid"
      :placeholder="placeholder"
      :disabled="disabled"
      autocomplete="off"
      autocapitalize="off"
      spellcheck="false"
      @input="onInput"
      @keydown="onKey"
      @keyup="align"
      @scroll="align"
      @blur="((open = false), align())"
      @paste="emit('paste', $event)"
    />
    <Teleport to="body">
      <ul v-if="shown" :id="listId" role="listbox" :aria-label="t(spot ? 'api.pane.variable.list' : 'api.pane.variable.suggestions')" class="menu pointer-events-auto fixed max-h-[260px]!" :style="{ left: `${place.left}px`, top: `${place.top}px`, width: `${place.width}px` }" @pointerdown.prevent>
        <li v-for="(o, i) in options" :id="`${listId}-${i}`" :key="`${o.text}${i}`" role="option" :aria-selected="i === index" class="menu-item font-mono text-xs" :class="i === index && 'bg-accent-soft'" :title="o.origin" @pointermove="index = i" @click="pick(o)">
          <span class="max-w-[60%] shrink-0 truncate">{{ o.text }}</span>
          <span v-if="o.detail" class="min-w-0 flex-1 truncate text-right text-muted">{{ o.detail }}</span>
        </li>
      </ul>
      <div v-else-if="tip" role="tooltip" class="pointer-events-none fixed z-[60] max-w-80 rounded-md border border-line bg-raised px-2.5 py-1.5 text-xs shadow-pop" :style="{ left: `${tip.left}px`, top: `${tip.top}px` }">
        <p class="line-clamp-4 font-mono [overflow-wrap:anywhere]" :class="tip.missing && 'text-danger'">{{ tip.value }}</p>
        <p class="mt-0.5 text-muted">{{ tip.origin }}</p>
      </div>
    </Teleport>
  </div>
</template>

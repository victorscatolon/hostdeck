<script setup lang="ts">
import { Check, ChevronDown, X } from "@lucide/vue";
import { PopoverContent, PopoverPortal, PopoverRoot, PopoverTrigger } from "reka-ui";
import { computed, nextTick, onBeforeUnmount, ref, shallowRef, useId, watch } from "vue";
import { useI18n } from "vue-i18n";
import UiSpinner from "@/components/ui/UiSpinner.vue";
import type { AppError } from "@/ipc/bindings/AppError";
import type { NamedItem } from "@/ipc/bindings/NamedItem";
import { opCancel } from "@/ipc/commands";
import { toAppError } from "@/lib/errors";
import { newId } from "@/lib/layout";

/** Chooses people or labels from a list the tool searches. With `many`, it answers when the list closes. */
const model = defineModel<NamedItem[]>({ required: true });
const props = defineProps<{ label: string; load: (text: string, opId: string) => Promise<NamedItem[]>; many?: boolean; /** Accepts what is typed. */ free?: boolean; placeholder?: string; id?: string; disabled?: boolean; invalid?: boolean }>();
const { t } = useI18n();
const listId = useId();
const open = ref(false);
const text = ref("");
const found = shallowRef<NamedItem[]>([]);
const chosen = shallowRef<NamedItem[]>([]);
const at = ref(0);
const busy = ref(false);
const error = shallowRef<AppError | null>(null);
const list = ref<HTMLElement | null>(null);
let current: string | null = null;
let timer: ReturnType<typeof setTimeout> | undefined;

function cancel() {
  clearTimeout(timer);
  if (current) void opCancel(current).catch(() => undefined);
  current = null;
}
async function search() {
  cancel();
  const mine = (current = newId());
  busy.value = true;
  try {
    const items = await props.load(text.value.trim(), mine);
    if (current !== mine) return;
    found.value = items;
    error.value = null;
    at.value = 0;
  } catch (e) {
    if (current === mine) error.value = toAppError(e);
  } finally {
    if (current === mine) {
      current = null;
      busy.value = false;
    }
  }
}
watch(text, () => {
  clearTimeout(timer);
  timer = setTimeout(() => void search(), 250);
});
const isOn = (item: NamedItem) => chosen.value.some((c) => c.id === item.id);
/** Those already chosen come first while nothing was typed. */
const items = computed<NamedItem[]>(() => {
  const typed = text.value.trim();
  const rest = typed ? found.value : [...chosen.value, ...found.value.filter((f) => !isOn(f))];
  const isNew = props.free && typed && !rest.some((i) => i.name.toLowerCase() === typed.toLowerCase());
  return isNew ? [...rest, { id: typed, name: typed }] : rest;
});
const isTyped = (item: NamedItem) => props.free && !found.value.some((f) => f.id === item.id) && !isOn(item);

function change(next: boolean) {
  open.value = next;
  if (next) {
    chosen.value = model.value;
    text.value = "";
    found.value = [];
    void search();
    return;
  }
  cancel();
  busy.value = false;
  if (props.many) commit();
}
const same = (a: NamedItem[], b: NamedItem[]) => a.length === b.length && a.every((x) => b.some((y) => y.id === x.id));
function commit() {
  if (!same(chosen.value, model.value)) model.value = chosen.value;
}
function toggle(item: NamedItem | undefined) {
  if (!item) return;
  if (props.many) {
    chosen.value = isOn(item) ? chosen.value.filter((c) => c.id !== item.id) : [...chosen.value, item];
    return;
  }
  chosen.value = [item];
  commit();
  change(false);
}
function clear() {
  chosen.value = [];
  commit();
  change(false);
}
async function key(e: KeyboardEvent) {
  const step = e.key === "ArrowDown" ? 1 : e.key === "ArrowUp" ? -1 : 0;
  if (step) {
    e.preventDefault();
    at.value = Math.max(0, Math.min(items.value.length - 1, at.value + step));
    await nextTick();
    list.value?.querySelector("[aria-selected=true]")?.scrollIntoView({ block: "nearest" });
  } else if (e.key === "Enter") {
    e.preventDefault();
    e.stopPropagation();
    toggle(items.value[at.value]);
  }
}
onBeforeUnmount(cancel);
</script>
<template>
  <PopoverRoot :open="open" @update:open="change">
    <PopoverTrigger :id="id" type="button" class="field flex h-auto min-h-7 items-center gap-1.5 py-[3px] text-left" :disabled="disabled" :aria-invalid="invalid" :aria-label="`${label}: ${model.map((m) => m.name).join(', ') || placeholder || t('boards.field.choose')}`">
      <span class="flex min-w-0 flex-1 flex-wrap gap-1" :class="!model.length && 'text-faint'">
        <template v-if="many"><span v-for="m in model" :key="m.id" class="max-w-full truncate rounded-sm bg-hover px-1.5 text-xs">{{ m.name }}</span></template>
        <span v-else-if="model.length" class="truncate">{{ model[0].name }}</span>
        <template v-if="!model.length">{{ placeholder ?? t("boards.field.choose") }}</template>
      </span>
      <ChevronDown :size="14" class="shrink-0 text-muted" aria-hidden="true" />
    </PopoverTrigger>
    <PopoverPortal>
      <PopoverContent class="menu w-[280px]" align="start" :side-offset="4" :collision-padding="8" :aria-label="label">
        <input v-model="text" type="text" class="field mb-1" :placeholder="t('boards.pickList.search')" :aria-label="t('boards.pickList.search')" role="combobox" aria-expanded="true" :aria-controls="listId" :aria-activedescendant="items[at] ? `${listId}-${at}` : undefined" autocomplete="off" spellcheck="false" @keydown="key" />
        <p v-if="error" role="alert" class="px-2 py-1.5 text-xs text-danger">{{ t(`errors.${error.code}.title`) }}</p>
        <div :id="listId" ref="list" role="listbox" :aria-label="label" :aria-multiselectable="many" class="max-h-64 overflow-y-auto">
          <div v-for="(item, i) in items" :id="`${listId}-${i}`" :key="item.id" role="option" :aria-selected="i === at" :aria-checked="isOn(item)" class="menu-item" :class="i === at && 'bg-accent-soft'" @pointermove="at = i" @click="toggle(item)">
            <span class="grid w-4 shrink-0 place-items-center text-muted"><Check v-if="isOn(item)" :size="14" aria-hidden="true" /></span>
            <span class="min-w-0 flex-1 truncate">{{ isTyped(item) ? t("boards.pickList.use", { text: item.name }) : item.name }}</span>
          </div>
        </div>
        <p v-if="busy && !found.length" class="flex items-center gap-2 px-2 py-1.5 text-muted" role="status"><UiSpinner :size="13" />{{ t("common.loading") }}</p>
        <p v-else-if="!items.length && !error" class="px-2 py-1.5 text-muted" role="status">{{ t("boards.pickList.none") }}</p>
        <button v-if="model.length" type="button" class="menu-item mt-1 w-full border-t border-line text-muted hover:bg-hover" @click="clear"><X :size="13" aria-hidden="true" />{{ t("boards.pickList.clear") }}</button>
      </PopoverContent>
    </PopoverPortal>
  </PopoverRoot>
</template>

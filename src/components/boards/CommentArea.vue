<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, ref, shallowRef, useId, useTemplateRef } from "vue";
import { useI18n } from "vue-i18n";
import type { BoardUser } from "@/ipc/bindings/BoardUser";
import { opCancel } from "@/ipc/commands";
import { mentionAt } from "@/lib/boards/text";
import { newId } from "@/lib/layout";

/** Comment being written. `@` looks for people of the board. */
const text = defineModel<string>({ required: true });
const props = defineProps<{ label: string; people: (search: string, opId: string) => Promise<BoardUser[]>; disabled?: boolean }>();
const emit = defineEmits<{ send: [] }>();
const { t } = useI18n();
const listId = useId();
const area = useTemplateRef<HTMLTextAreaElement>("area");
const found = shallowRef<BoardUser[]>([]);
const at = ref(0);
let from: number | null = null;
let current: string | null = null;
let timer: ReturnType<typeof setTimeout> | undefined;
const open = computed(() => found.value.length > 0);

function close() {
  clearTimeout(timer);
  if (current) void opCancel(current).catch(() => undefined);
  current = null;
  from = null;
  found.value = [];
}
function look() {
  const { value, selectionStart } = area.value!;
  const mention = mentionAt(value, selectionStart);
  close();
  if (!mention) return;
  from = mention.from;
  timer = setTimeout(() => void search(mention.search), 200);
}
async function search(typed: string) {
  const mine = (current = newId());
  // Without an answer there is no list, and the text is sent as it is.
  const people = await props.people(typed, mine).catch(() => []);
  if (current !== mine) return;
  current = null;
  found.value = people.filter((p) => p.mention).slice(0, 8);
  at.value = 0;
}
async function choose(person: BoardUser) {
  if (from === null) return;
  const cursor = area.value!.selectionStart;
  const before = `${text.value.slice(0, from)}${person.mention} `;
  text.value = before + text.value.slice(cursor);
  close();
  await nextTick();
  area.value?.focus();
  area.value?.setSelectionRange(before.length, before.length);
}
function key(e: KeyboardEvent) {
  if (e.key === "Enter" && (e.ctrlKey || e.metaKey)) {
    e.preventDefault();
    close();
    return emit("send");
  }
  if (e.key === "Escape") {
    // It closes the list, and never the card with what was typed.
    e.stopPropagation();
    return close();
  }
  if (!open.value) return;
  const step = e.key === "ArrowDown" ? 1 : e.key === "ArrowUp" ? -1 : 0;
  if (step) at.value = (at.value + step + found.value.length) % found.value.length;
  else if (e.key === "Enter" || e.key === "Tab") void choose(found.value[at.value]);
  else return;
  e.preventDefault();
}
onBeforeUnmount(close);
</script>
<template>
  <div class="relative">
    <textarea ref="area" v-model="text" class="field" rows="3" role="combobox" aria-autocomplete="list" :aria-expanded="open" :aria-controls="listId" :aria-activedescendant="open ? `${listId}-${at}` : undefined" :aria-label="label" :placeholder="label" :disabled="disabled" @input="look" @click="look" @keydown="key" @blur="close" />
    <div v-show="open" :id="listId" role="listbox" class="menu absolute inset-x-0 bottom-full z-20 mb-1" :aria-label="t('boards.card.mention')">
      <div v-for="(p, i) in found" :id="`${listId}-${i}`" :key="p.id" role="option" :aria-selected="i === at" class="menu-item" :class="i === at && 'bg-accent-soft'" @pointermove="at = i" @pointerdown.prevent="choose(p)"><span class="truncate">{{ p.name }}</span></div>
    </div>
  </div>
</template>

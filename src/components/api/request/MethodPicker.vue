<script setup lang="ts">
import { ChevronDown } from "@lucide/vue";
import { computed, nextTick, ref, useId } from "vue";
import { useI18n } from "vue-i18n";
import { isMethod, methodClass, METHODS } from "@/lib/api/method";

/** Any token is a method: the list only has the usual ones. */
const model = defineModel<string>({ required: true });
const { t } = useI18n();
const listId = useId();
const input = ref<HTMLInputElement | null>(null);
const text = ref<string | null>(null);
const open = ref(false);
const index = ref(-1);
const place = ref({ left: 0, top: 0 });
const current = computed(() => model.value || "GET");
const options = computed(() => {
  const typed = (text.value ?? "").toUpperCase();
  const found = METHODS.filter((m) => m.startsWith(typed));
  return typed && typed !== current.value.toUpperCase() && found.length ? found : METHODS;
});
async function show() {
  const r = input.value!.getBoundingClientRect();
  place.value = { left: r.left, top: r.bottom + 5 };
  open.value = true;
  index.value = options.value.findIndex((m) => m === current.value.toUpperCase());
  await nextTick();
  input.value?.select();
}
function commit(value: string) {
  const known = METHODS.find((m) => m === value.toUpperCase());
  if (isMethod(value)) model.value = known ?? value;
  text.value = null;
  open.value = false;
}
function onKey(e: KeyboardEvent) {
  const n = options.value.length;
  if (e.key === "ArrowDown" || e.key === "ArrowUp") {
    if (!open.value) void show();
    else index.value = (index.value + (e.key === "ArrowDown" ? 1 : -1) + n) % n;
  } else if (e.key === "Enter" && !e.ctrlKey && !e.metaKey && open.value) commit(index.value >= 0 ? options.value[index.value] : (text.value ?? current.value));
  else if (e.key === "Escape" && open.value) {
    text.value = null;
    open.value = false;
  } else return;
  e.preventDefault();
  e.stopPropagation();
}
function onInput(e: Event) {
  text.value = (e.target as HTMLInputElement).value.trim();
  open.value = true;
  index.value = -1;
}
</script>
<template>
  <div class="field relative flex w-[92px]! shrink-0 items-center p-0! focus-within:outline-2 focus-within:-outline-offset-1 focus-within:outline-accent">
    <input
      ref="input"
      :value="text ?? current"
      type="text"
      class="h-full w-full bg-transparent pl-2.5 pr-5 font-mono text-xs font-semibold uppercase outline-none"
      :class="methodClass(current)"
      role="combobox"
      aria-autocomplete="list"
      :aria-expanded="open"
      :aria-controls="open ? listId : undefined"
      :aria-activedescendant="open && index >= 0 ? `${listId}-${index}` : undefined"
      :aria-label="t('api.pane.request.method')"
      autocomplete="off"
      spellcheck="false"
      @click="show"
      @input="onInput"
      @keydown="onKey"
      @blur="commit(text ?? current)"
    />
    <ChevronDown :size="12" class="pointer-events-none absolute right-1.5 text-muted" aria-hidden="true" />
    <Teleport to="body">
      <ul v-if="open" :id="listId" role="listbox" :aria-label="t('api.pane.request.method')" class="menu fixed min-w-[130px]!" :style="{ left: `${place.left}px`, top: `${place.top}px` }" @pointerdown.prevent>
        <li v-for="(m, i) in options" :id="`${listId}-${i}`" :key="m" role="option" :aria-selected="i === index" class="menu-item font-mono text-xs font-semibold" :class="i === index ? 'bg-accent-soft' : methodClass(m)" @pointermove="index = i" @click="commit(m)">{{ m }}</li>
      </ul>
    </Teleport>
  </div>
</template>

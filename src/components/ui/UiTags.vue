<script setup lang="ts">
import { X } from "@lucide/vue";
import { ref } from "vue";
const model = defineModel<string[]>({ required: true });
const props = defineProps<{ id?: string; suggestions?: string[] }>();
const text = ref("");
const listId = `${props.id ?? "tags"}-list`;
function add() {
  const parts = text.value.split(",").map((s) => s.trim()).filter(Boolean);
  if (parts.length) model.value = [...new Set([...model.value, ...parts])];
  text.value = "";
}
function onKey(e: KeyboardEvent) {
  if ((e.key === "Enter" || e.key === ",") && text.value.trim()) {
    e.preventDefault();
    add();
  } else if (e.key === "Backspace" && !text.value) model.value = model.value.slice(0, -1);
}
</script>
<template>
  <div class="field flex h-auto min-h-7 flex-wrap items-center gap-1 py-[3px] focus-within:outline-2 focus-within:-outline-offset-1 focus-within:outline-accent">
    <span v-for="tag in model" :key="tag" class="inline-flex items-center gap-1 rounded-sm bg-hover pl-1.5 text-xs">
      {{ tag }}
      <button type="button" class="grid size-[18px] place-items-center rounded-sm text-muted hover:text-text" :aria-label="$t('common.removeItem', { name: tag })" @click="model = model.filter((x) => x !== tag)">
        <X :size="11" aria-hidden="true" />
      </button>
    </span>
    <input :id="id" v-model="text" :list="listId" class="h-5 min-w-20 flex-1 bg-transparent outline-none" @keydown="onKey" @blur="add" />
    <datalist :id="listId"><option v-for="s in suggestions?.filter((x) => !model.includes(x))" :key="s" :value="s" /></datalist>
  </div>
</template>

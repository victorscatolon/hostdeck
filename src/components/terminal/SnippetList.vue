<script setup lang="ts">
import { Pencil, Play, Plus } from "@lucide/vue";
import { computed, ref } from "vue";
import { useI18n } from "vue-i18n";
import IconButton from "@/components/ui/IconButton.vue";
import UiEmpty from "@/components/ui/UiEmpty.vue";
import type { Snippet } from "@/ipc/bindings/Snippet";
import { snippetInput } from "@/lib/actions";
import { newSnippet } from "@/lib/defaults";
import { score } from "@/lib/fuzzy";
import { useEntities } from "@/stores/entities";
import type { TerminalDelivery } from "@/stores/tabs";
import { useUi } from "@/stores/ui";

defineProps<{ disabled: boolean }>();
const emit = defineEmits<{ insert: [text: string]; run: [text: string]; deliver: [item: TerminalDelivery] }>();
const { t } = useI18n();
const entities = useEntities();
const ui = useUi();
const search = ref("");
const list = computed(() => entities.lists.snippet.filter((s) => !search.value.trim() || score(search.value, [s.name, s.description, s.body, ...s.tags].join(" ")) > 0));
async function send(s: Snippet, how: "insert" | "run") {
  const input = await snippetInput(s);
  if (!input) return;
  if ("call" in input) emit("deliver", { type: "snippet", call: input.call, submit: how === "run" });
  else if (how === "run") emit("run", input.text);
  else emit("insert", input.text);
}
</script>
<template>
  <div class="flex h-full flex-col">
    <div class="flex items-center gap-1 p-1.5">
      <input v-model="search" type="text" class="field" :placeholder="t('snippet.search')" :aria-label="t('snippet.search')" />
      <IconButton :icon="Plus" :label="t('snippet.new')" @click="ui.open('snippet', { value: newSnippet() })" />
    </div>
    <UiEmpty v-if="!entities.lists.snippet.length" small :title="t('snippet.empty')" :body="t('terminal.noSnippetsBody')" />
    <p v-else-if="!list.length" class="px-3 py-4 text-muted">{{ t("sidebar.nothing") }}</p>
    <ul v-else class="min-h-0 flex-1 overflow-y-auto border-t border-line">
      <li v-for="s in list" :key="s.id" class="group flex items-start border-b border-line pr-1 hover:bg-hover">
        <button type="button" class="min-w-0 flex-1 px-2.5 py-1.5 text-left focus-visible:-outline-offset-2" :disabled="disabled" :aria-label="t('terminal.insertNamed', { name: s.name })" :title="s.description || t('snippet.insert')" @click="send(s, 'insert')">
          <span class="block truncate font-medium">{{ s.name }}</span>
          <span class="block truncate font-mono text-xs text-muted">{{ s.body }}</span>
        </button>
        <span class="mt-1.5 flex shrink-0">
          <IconButton class="opacity-0 focus-visible:opacity-100 group-hover:opacity-100" :icon="Pencil" :size="13" :label="t('common.edit')" @click="ui.open('snippet', { value: s })" />
          <IconButton :icon="Play" :size="13" :label="t('terminal.runNamed', { name: s.name })" :disabled="disabled" @click="send(s, 'run')" />
        </span>
      </li>
    </ul>
  </div>
</template>

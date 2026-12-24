<script setup lang="ts">
import { Bookmark, CircleQuestionMark, Search, X } from "@lucide/vue";
import { PopoverContent, PopoverPortal, PopoverRoot, PopoverTrigger } from "reka-ui";
import { nextTick, ref, shallowRef, watch } from "vue";
import { useI18n } from "vue-i18n";
import IconButton from "@/components/ui/IconButton.vue";
import UiCheck from "@/components/ui/UiCheck.vue";
import UiError from "@/components/ui/UiError.vue";
import type { AppError } from "@/ipc/bindings/AppError";
import type { Notebook } from "@/ipc/bindings/Notebook";
import type { NoteMatches } from "@/ipc/bindings/NoteMatches";
import { notesSearch } from "@/ipc/commands";
import { toAppError } from "@/lib/errors";
import { useNotes } from "@/stores/notes";
import { useUi } from "@/stores/ui";
import MatchList from "../MatchList.vue";

const props = defineProps<{ notebook: Notebook }>();
const notes = useNotes();
const ui = useUi();
const { t } = useI18n();
const STEP = 100;
const input = ref<HTMLInputElement | null>(null);
const everywhere = ref<boolean | "indeterminate">(false);
const limit = ref(STEP);
const results = shallowRef<NoteMatches[] | null>(null);
const error = shallowRef<AppError | null>(null);
const helpOpen = ref(false);

const OPERATORS = [
  ["words", "nginx proxy"],
  ["phrase", '"connection refused"'],
  ["or", "mysql OR postgres"],
  ["not", "-draft"],
  ["file", "file:runbook"],
  ["path", "path:Projects"],
  ["tag", "tag:#server"],
  ["line", "line:(port 443)"],
  ["section", "section:(restart nginx)"],
  ["property", "[status:open]"],
  ["task", "task-todo:deploy"],
  ["regex", "/10\\.0\\.\\d+/"],
] as const;

let run = 0;
async function search() {
  const mine = ++run;
  const query = notes.query.trim();
  if (!query) {
    results.value = null;
    error.value = null;
    return;
  }
  try {
    const found = await notesSearch(everywhere.value ? null : props.notebook.id, query, limit.value);
    if (mine !== run) return;
    results.value = found;
    error.value = null;
  } catch (e) {
    if (mine === run) error.value = toAppError(e);
  }
}
let timer: ReturnType<typeof setTimeout> | undefined;
function later(ms: number) {
  clearTimeout(timer);
  timer = setTimeout(() => void search(), ms);
}
watch(() => notes.query, () => {
  limit.value = STEP;
  later(180);
});
watch([everywhere, () => props.notebook.id, limit], () => later(0), { immediate: true });
watch(() => notes.changes, () => later(500));
watch(
  () => notes.focusSearch,
  async (n) => {
    if (!n) return;
    await nextTick();
    input.value?.focus();
    input.value?.select();
  },
  { immediate: true, flush: "post" },
);
async function keep() {
  const query = notes.query.trim();
  if (!props.notebook.bookmarks.some((b) => b.type === "search" && b.query === query)) {
    await notes.saveNotebook({ ...props.notebook, bookmarks: [...props.notebook.bookmarks, { type: "search", query }] });
  }
  ui.ok(t("notes.shell.search.bookmarked"));
}
function example(text: string) {
  notes.query = text;
  helpOpen.value = false;
  setTimeout(() => input.value?.focus(), 0);
}
</script>
<template>
  <div class="flex min-h-0 flex-1 flex-col">
    <div class="flex items-center gap-0.5 px-2 pb-1">
      <div class="relative min-w-0 flex-1">
        <Search :size="13" class="pointer-events-none absolute left-2 top-[7.5px] text-faint" aria-hidden="true" />
        <input ref="input" v-model="notes.query" type="text" class="field px-7!" spellcheck="false" :placeholder="t('notes.shell.search.placeholder')" :aria-label="t('notes.shell.search.label')" @keydown.esc="notes.query = ''" @keydown.enter="later(0)" />
        <button v-if="notes.query" type="button" class="icon-btn absolute right-0.5 top-px" :aria-label="t('common.clear')" @click="notes.query = ''; input?.focus()"><X :size="13" aria-hidden="true" /></button>
      </div>
      <PopoverRoot v-model:open="helpOpen">
        <PopoverTrigger as-child><IconButton :icon="CircleQuestionMark" :label="t('notes.shell.search.help')" /></PopoverTrigger>
        <PopoverPortal>
          <PopoverContent class="menu w-[380px]" align="start" :side-offset="4" :collision-padding="8" :aria-label="t('notes.shell.search.help')">
            <button v-for="[id, text] in OPERATORS" :key="id" type="button" class="menu-item w-full text-left hover:bg-accent-soft focus-visible:bg-accent-soft" @click="example(text)">
              <code class="w-40 shrink-0 truncate font-mono text-xs">{{ text }}</code>
              <span class="min-w-0 flex-1 text-muted">{{ t(`notes.shell.search.operators.${id}`) }}</span>
            </button>
          </PopoverContent>
        </PopoverPortal>
      </PopoverRoot>
    </div>
    <div class="flex h-7 items-center gap-2 px-2.5 text-xs text-muted">
      <UiCheck v-if="notes.notebooks.length > 1" v-model="everywhere" :label="t('notes.shell.search.all')" />
      <span class="flex-1" />
      <template v-if="results && !error">
        <span role="status" class="tabular-nums">{{ t("notes.shell.search.results", { n: results.length }, results.length) }}{{ results.length >= limit ? "+" : "" }}</span>
        <IconButton class="size-6!" :icon="Bookmark" :size="13" :label="t('notes.shell.search.bookmark')" @click="keep().catch(ui.fail)" />
      </template>
    </div>
    <div class="min-h-0 flex-1 overflow-y-auto px-1.5 pb-4">
      <p v-if="error?.code === 'invalidInput'" role="alert" class="px-2 py-2 text-danger">{{ t("notes.shell.search.invalid") }}</p>
      <UiError v-else-if="error" class="mx-1" :error="error" inline @retry="search" />
      <p v-else-if="!results" class="px-2 py-2 text-muted">{{ t("notes.shell.search.hint") }}</p>
      <p v-else-if="!results.length" class="px-2 py-2 text-muted">{{ t("notes.shell.search.nothing") }}</p>
      <template v-else>
        <MatchList :groups="results" :label="t('notes.shell.search.label')" />
        <button v-if="results.length >= limit" type="button" class="btn ml-2 mt-2" @click="limit += STEP">{{ t("notes.shell.search.more") }}</button>
      </template>
    </div>
  </div>
</template>

<script setup lang="ts">
import { openUrl } from "@tauri-apps/plugin-opener";
import { ExternalLink } from "@lucide/vue";
import { computed, ref, useId } from "vue";
import { useI18n } from "vue-i18n";
import { useUi } from "@/stores/ui";

/** One way of creating the token. Each step is one short sentence. */
export interface TutorialWay {
  id: string;
  label: string;
  steps: string[];
  /** Page where the token is created. `null` while the address of the account is missing. */
  url: string | null;
}
/** With one way there are no tabs. `problems` is what may go wrong and what to do. */
const props = defineProps<{ ways: TutorialWay[]; problems: { when: string; then: string }[] }>();
const { t } = useI18n();
const ui = useUi();
const id = useId();
const chosen = ref<string | null>(null);
const way = computed(() => props.ways.find((w) => w.id === chosen.value) ?? props.ways[0]);
const open = (url: string) => openUrl(url).catch(ui.fail);
</script>
<template>
  <section class="flex flex-col gap-3 rounded-md bg-panel px-4 py-3" :aria-labelledby="id">
    <h3 :id="id" class="font-semibold">{{ t("accounts.tutorial") }}</h3>
    <div v-if="ways.length > 1" class="flex flex-wrap gap-1" role="group" :aria-labelledby="id">
      <button v-for="w in ways" :key="w.id" type="button" class="h-7 rounded-sm px-2" :class="w === way ? 'bg-accent-soft font-medium' : 'text-muted hover:bg-hover hover:text-text'" :aria-pressed="w === way" @click="chosen = w.id">{{ w.label }}</button>
    </div>
    <template v-if="way">
      <ol class="flex list-decimal flex-col gap-1.5 pl-5 marker:text-faint"><li v-for="(step, i) in way.steps" :key="i">{{ step }}</li></ol>
      <button type="button" class="btn self-start" :disabled="!way.url" @click="way.url && open(way.url)"><ExternalLink :size="14" aria-hidden="true" />{{ t("accounts.openTokenPage") }}</button>
      <p v-if="!way.url" class="text-xs text-faint">{{ t("accounts.addressFirst") }}</p>
    </template>
    <details v-if="problems.length">
      <summary class="cursor-pointer text-muted">{{ t("accounts.problems") }}</summary>
      <dl class="mt-2 flex flex-col gap-2"><div v-for="p in problems" :key="p.when"><dt class="font-medium">{{ p.when }}</dt><dd class="text-muted">{{ p.then }}</dd></div></dl>
    </details>
    <p class="text-xs text-faint">{{ t("accounts.likePassword") }}</p>
  </section>
</template>

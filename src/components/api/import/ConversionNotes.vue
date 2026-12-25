<script setup lang="ts">
import { computed } from "vue";
import { useI18n } from "vue-i18n";
import type { ApiConversionNote } from "@/ipc/bindings/ApiConversionNote";
import { groupNotes } from "@/lib/api/collections/notes";
/** What was left out, changed or deserves attention, grouped by reason. */
const props = defineProps<{ notes: ApiConversionNote[]; title?: string }>();
const { t } = useI18n();
const groups = computed(() => groupNotes(props.notes));
</script>
<template>
  <section v-if="notes.length">
    <h3 v-if="title" class="mb-1 text-xs font-medium text-muted">{{ title }}</h3>
    <div class="rounded-md border border-line bg-bg">
      <details v-for="g in groups" :key="g.code" class="border-b border-line last:border-0">
        <summary class="flex cursor-pointer items-baseline gap-2 px-2.5 py-1.5 hover:bg-hover">
          <span class="min-w-0 flex-1">{{ t(`api.shell.note.code.${g.code}.title`, { n: g.items.length }, g.items.length) }}</span>
          <span class="shrink-0 text-xs" :class="g.level === 'info' ? 'text-faint' : 'text-muted'">{{ t(`api.shell.note.level.${g.level}`) }}</span>
        </summary>
        <p class="px-2.5 pb-1.5 text-muted">{{ t(`api.shell.note.code.${g.code}.body`) }}</p>
        <ul class="selectable max-h-40 overflow-y-auto px-2.5 pb-2 text-xs">
          <li v-for="(n, i) in g.items" :key="i" class="[overflow-wrap:anywhere]"><span>{{ n.place || t("api.shell.note.whole") }}</span><span v-if="n.detail" class="font-mono text-muted">: {{ n.detail }}</span></li>
        </ul>
      </details>
    </div>
  </section>
</template>

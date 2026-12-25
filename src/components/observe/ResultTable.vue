<script setup lang="ts">
import { computed } from "vue";
import { useI18n } from "vue-i18n";

/** Values as text, never as HTML: they come from the sources. */
const props = defineProps<{ columns: string[]; rows: (string | null)[][]; truncated?: boolean; label: string }>();
const { t } = useI18n();
const isNumber = (v: string | null) => v === null || /^[-+]?[\d.,]+(\s?[%\w/]+)?$/.test(v);
const right = computed(() => props.columns.map((_, c) => props.rows.length > 0 && props.rows.some((r) => r[c] !== null) && props.rows.every((r) => isNumber(r[c] ?? null))));
</script>
<template>
  <div class="h-full overflow-auto" tabindex="0" role="region" :aria-label="label">
    <p v-if="!rows.length" class="grid h-full place-items-center text-muted">{{ t("observe.dashboard.noRows") }}</p>
    <table v-else class="selectable w-full border-collapse text-xs">
      <thead class="sticky top-0 bg-bg">
        <tr class="border-b border-line text-muted"><th v-for="(c, i) in columns" :key="i" scope="col" class="whitespace-nowrap px-2 py-1 font-medium" :class="right[i] ? 'text-right' : 'text-left'">{{ c }}</th></tr>
      </thead>
      <tbody>
        <tr v-for="(r, y) in rows" :key="y" class="border-b border-line last:border-0 hover:bg-hover">
          <td v-for="(_, x) in columns" :key="x" class="max-w-[26rem] truncate px-2 py-1" :class="[right[x] && 'text-right tabular-nums', r[x] === null && 'text-faint']" :title="r[x] ?? undefined">{{ r[x] ?? "NULL" }}</td>
        </tr>
      </tbody>
    </table>
    <p v-if="truncated" class="px-2 py-1.5 text-xs text-muted">{{ t("observe.dashboard.truncated", { n: rows.length }) }}</p>
  </div>
</template>

<script setup lang="ts">
import { computed, ref, watch } from "vue";
import { diffRows, unifiedRows } from "@/lib/notes/diff-rows";

const props = defineProps<{ old: string; now: string; split: boolean; oldLabel: string; nowLabel: string }>();
const STEP = 1500;
const limit = ref(STEP);
const paired = computed(() => diffRows(props.old, props.now));
const rows = computed(() => (props.split ? paired.value : unifiedRows(paired.value)));
watch([() => props.old, () => props.now], () => (limit.value = STEP));
</script>
<template>
  <p v-if="!rows.length" class="p-4 text-muted">{{ $t("notes.shell.history.same") }}</p>
  <template v-else>
    <table class="selectable w-full table-fixed border-collapse font-mono text-xs">
      <colgroup v-if="split"><col class="w-11" /><col /><col class="w-11" /><col /></colgroup>
      <colgroup v-else><col class="w-11" /><col class="w-11" /><col /></colgroup>
      <thead v-if="split" class="sticky top-0 bg-panel text-left font-sans text-muted">
        <tr>
          <th colspan="2" class="border-b border-line px-2 py-1 font-medium">{{ oldLabel }}</th>
          <th colspan="2" class="border-b border-l border-line px-2 py-1 font-medium">{{ nowLabel }}</th>
        </tr>
      </thead>
      <tbody>
        <template v-for="(r, i) in rows.slice(0, limit)" :key="i">
          <tr v-if="r.kind === 'skip'">
            <td :colspan="split ? 4 : 3" class="border-y border-line bg-panel px-3 py-0.5 font-sans text-faint">{{ $t("notes.shell.history.skipped", { n: r.count }, r.count) }}</td>
          </tr>
          <tr v-else-if="split" class="align-top">
            <td class="no">{{ r.old?.no }}</td>
            <td class="text" :class="r.kind === 'change' && (r.old ? 'bg-danger-soft' : 'bg-panel')"><span v-if="r.kind === 'change' && r.old" class="sr-only">{{ $t("notes.shell.history.removed") }}: </span>{{ r.old?.text }}</td>
            <td class="no border-l border-line">{{ r.now?.no }}</td>
            <td class="text" :class="r.kind === 'change' && (r.now ? 'bg-accent-soft' : 'bg-panel')"><span v-if="r.kind === 'change' && r.now" class="sr-only">{{ $t("notes.shell.history.added") }}: </span>{{ r.now?.text }}</td>
          </tr>
          <tr v-else class="align-top" :class="r.kind === 'change' && (r.old ? 'bg-danger-soft' : 'bg-accent-soft')">
            <td class="no">{{ r.old?.no }}</td>
            <td class="no">{{ r.now?.no }}</td>
            <td class="text"><span class="mr-2 inline-block w-2 text-muted">{{ r.kind === "same" ? "" : r.old ? "-" : "+" }}</span>{{ (r.now ?? r.old)?.text }}</td>
          </tr>
        </template>
      </tbody>
    </table>
    <button v-if="rows.length > limit" type="button" class="btn m-3" @click="limit += STEP">{{ $t("notes.shell.history.more") }}</button>
  </template>
</template>
<style scoped>
.no {
  padding: 1px 6px;
  text-align: right;
  color: var(--faint);
  user-select: none;
}
.text {
  padding: 1px 6px;
  white-space: pre-wrap;
  overflow-wrap: anywhere;
}
</style>

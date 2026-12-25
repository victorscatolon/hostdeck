<script setup lang="ts">
/** A block of lines, drawn again only when it changes. The text is always text: nothing in it becomes markup. */
import { useI18n } from "vue-i18n";
import { splitMatches, type LogRow } from "@/lib/containers/logs";
import { shortMoment } from "@/lib/observe/explore-rows";
defineProps<{ rows: readonly LogRow[]; query: string; times: boolean; /** Line of the current match, when it is in this block. */ current: number | null }>();
const { t } = useI18n();
</script>
<template>
  <div class="log-block">
    <template v-for="r in rows" :key="r.id">
      <div v-if="r.kind === 'gap'" class="my-1 select-none border-y border-line px-3 font-sans text-faint">{{ t("containers.logs.gap") }}</div>
      <div v-else class="flex pr-3 hover:bg-hover" :class="r.id === current && 'bg-accent-soft!'" :data-line="r.id">
        <span class="w-10 shrink-0 select-none pl-3 text-2xs leading-[18px] text-faint"><template v-if="r.kind === 'stderr'"><span aria-hidden="true" :title="t('containers.logs.stderrLabel')">{{ t("containers.logs.stderr") }}</span><span class="sr-only">{{ t("containers.logs.stderrLabel") }}</span></template></span>
        <span v-if="times" class="shrink-0 select-none pr-3 tabular-nums text-faint">{{ r.time === null ? "" : shortMoment(r.time, true) }}</span>
        <span class="line min-w-0 flex-1 whitespace-pre-wrap [overflow-wrap:anywhere]"><template v-if="query"><template v-for="(part, i) in splitMatches(r.text, query)" :key="i"><mark v-if="i % 2" class="rounded-[2px] bg-accent text-on-accent">{{ part }}</mark><template v-else>{{ part }}</template></template></template><template v-else>{{ r.text || "\u00a0" }}</template></span>
      </div>
    </template>
  </div>
</template>
<style scoped>
/* Out of sight, the browser neither lays out nor paints it. */
.log-block {
  content-visibility: auto;
  contain-intrinsic-size: auto 3600px;
}
</style>

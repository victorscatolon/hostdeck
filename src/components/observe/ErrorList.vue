<script setup lang="ts">
import { ref } from "vue";
import { useI18n } from "vue-i18n";
import type { ErrorGroup } from "@/ipc/bindings/ErrorGroup";
import { formatNumber } from "@/lib/format";
import { fullMoment, timeAgo, useRows } from "@/lib/observe/explore-rows";

const props = defineProps<{ groups: ErrorGroup[] }>();
const emit = defineEmits<{ open: [group: ErrorGroup] }>();
const { t } = useI18n();
const ROW = 46;
const box = ref<HTMLElement | null>(null);
const { drawn, offsets, total, active, onKey } = useRows(box, () => props.groups.map(() => ROW));
</script>
<template>
  <div ref="box" class="@container h-full overflow-y-auto" role="list" :aria-label="t('observe.explore.signal.errors')" @keydown="onKey">
    <div class="relative" :style="{ height: `${total}px` }">
      <div v-for="i in drawn" :key="i" role="listitem" :aria-setsize="groups.length" :aria-posinset="i + 1" class="absolute inset-x-0" :style="{ transform: `translateY(${offsets[i]}px)` }">
        <button type="button" :data-row="i" :tabindex="i === active ? 0 : -1" class="row flex w-full items-center gap-4 border-b border-line px-3 text-left hover:bg-hover" :style="{ height: `${ROW}px` }" @focus="active = i" @click="emit('open', groups[i])">
          <span class="min-w-0 flex-1">
            <span class="flex items-baseline gap-2">
              <span class="min-w-0 truncate font-semibold">{{ groups[i].kind || t("observe.explore.unknownError") }}</span>
              <span v-if="groups[i].service" class="max-w-[40%] shrink-0 truncate text-xs text-muted">{{ groups[i].service }}</span>
            </span>
            <span class="block truncate font-mono text-xs text-muted">{{ groups[i].message.slice(0, 400) }}</span>
          </span>
          <span v-if="groups[i].firstMs" class="hidden w-28 shrink-0 text-right text-xs text-muted @2xl:block" :title="fullMoment(groups[i].firstMs!)">{{ t("observe.explore.first", { when: timeAgo(groups[i].firstMs!) }) }}</span>
          <span v-if="groups[i].lastMs" class="hidden w-28 shrink-0 text-right text-xs text-muted @md:block" :title="fullMoment(groups[i].lastMs!)">{{ t("observe.explore.last", { when: timeAgo(groups[i].lastMs!) }) }}</span>
          <span class="w-14 shrink-0 text-right font-semibold tabular-nums" :aria-label="t('observe.explore.times', { n: formatNumber(groups[i].count) }, groups[i].count)">{{ formatNumber(groups[i].count) }}×</span>
        </button>
      </div>
    </div>
  </div>
</template>
<style scoped>
.row:focus-visible {
  outline-offset: -2px;
}
</style>

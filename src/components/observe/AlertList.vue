<script setup lang="ts">
import { BellOff, CircleAlert, ExternalLink, Info, TriangleAlert } from "@lucide/vue";
import { computed } from "vue";
import { useI18n } from "vue-i18n";
import IconButton from "@/components/ui/IconButton.vue";
import type { Alert } from "@/ipc/bindings/Alert";
import { webUrl } from "@/lib/observe/explore";
import { openWeb } from "@/lib/observe/explore-query";
import { fullMoment, timeAgo } from "@/lib/observe/explore-rows";

const props = defineProps<{ alerts: Alert[] }>();
const { t } = useI18n();
const ICONS = { critical: CircleAlert, warning: TriangleAlert, info: Info };
const RANK = { critical: 0, warning: 1, info: 2 };
/** Silenced ones last: someone already knows about them. */
const list = computed(() => [...props.alerts].sort((a, b) => Number(a.silenced) - Number(b.silenced) || RANK[a.severity] - RANK[b.severity] || (b.sinceMs ?? 0) - (a.sinceMs ?? 0)));
const labels = (a: Alert) => Object.entries(a.labels).filter(([k]) => k !== "alertname" && k !== "severity").map(([k, v]) => `${k}=${v}`).join("  ");
</script>
<template>
  <ul class="h-full overflow-y-auto" :aria-label="t('observe.explore.signal.alerts')">
    <li v-for="(a, i) in list" :key="i" class="alert flex items-start gap-2.5 border-b border-line px-3 py-2">
      <component :is="a.silenced ? BellOff : ICONS[a.severity]" :size="15" class="mt-px shrink-0" :class="a.silenced ? 'text-faint' : a.severity === 'critical' ? 'text-danger' : 'text-muted'" aria-hidden="true" />
      <div class="selectable min-w-0 flex-1">
        <p class="flex flex-wrap items-baseline gap-x-2">
          <span class="font-semibold [overflow-wrap:anywhere]" :class="a.silenced && 'text-muted'">{{ a.name }}</span>
          <span class="text-xs" :class="a.severity === 'critical' && !a.silenced ? 'font-medium text-danger' : 'text-muted'">{{ t(`observe.explore.severity.${a.severity}`) }}<template v-if="a.silenced"> · {{ t("observe.explore.silenced") }}</template></span>
          <span v-if="a.sinceMs" class="text-xs text-muted" :title="fullMoment(a.sinceMs)">{{ timeAgo(a.sinceMs) }}</span>
        </p>
        <p v-if="a.summary" class="text-muted [overflow-wrap:anywhere]">{{ a.summary }}</p>
        <p v-if="labels(a)" class="mt-0.5 font-mono text-2xs text-faint [overflow-wrap:anywhere]">{{ labels(a) }}</p>
      </div>
      <IconButton v-if="webUrl(a.url)" :icon="ExternalLink" :size="14" :label="t('observe.explore.openAlert', { name: a.name })" @click="openWeb(a.url)" />
    </li>
  </ul>
</template>
<style scoped>
/* What is out of sight is not laid out: there may be hundreds. */
.alert {
  content-visibility: auto;
  contain-intrinsic-size: auto 52px;
}
</style>

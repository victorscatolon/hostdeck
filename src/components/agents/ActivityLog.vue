<script setup lang="ts">
import { Ban, Bot, CircleAlert, CircleSlash, Hourglass, Trash2 } from "@lucide/vue";
import { computed, ref } from "vue";
import { useI18n } from "vue-i18n";
import EnvBadge from "@/components/EnvBadge.vue";
import IconButton from "@/components/ui/IconButton.vue";
import UiEmpty from "@/components/ui/UiEmpty.vue";
import UiSearch from "@/components/ui/UiSearch.vue";
import UiSpinner from "@/components/ui/UiSpinner.vue";
import type { McpActivity } from "@/ipc/bindings/McpActivity";
import { ACTION_ICONS, AREA_ICONS } from "@/lib/agents/areas";
import { useMcp } from "@/stores/mcp";
import { useUi } from "@/stores/ui";

const { t, locale } = useI18n();
const mcp = useMcp();
const ui = useUi();
const search = ref("");
const open = ref<string | null>(null);
const CHANGES = new Set(["write", "delete", "execute", "command", "fileWrite", "transfer", "send"]);
const shown = computed(() => {
  const words = search.value.trim().toLowerCase();
  if (!words) return mcp.log;
  return mcp.log.filter((a) => [a.client, a.tool, a.target, a.detail, t(`agents.log.action.${a.action}`), t(`agents.log.outcome.${a.outcome}`)].join(" ").toLowerCase().includes(words));
});
const time = computed(() => new Intl.DateTimeFormat(locale.value, { hour: "2-digit", minute: "2-digit", second: "2-digit" }));
const took = (a: McpActivity) => (a.elapsedMs < 1000 ? `${a.elapsedMs} ms` : `${(a.elapsedMs / 1000).toFixed(1)} s`);
const bad = (a: McpActivity) => a.outcome === "failed" || a.outcome === "denied";
</script>
<template>
  <section class="flex min-h-0 flex-col" :aria-label="t('agents.log.title')">
    <header class="flex shrink-0 items-center gap-2 border-b border-line px-3 py-2">
      <h2 class="font-semibold">{{ t("agents.log.title") }}</h2>
      <UiSearch v-model="search" class="ml-auto max-w-56!" :label="t('agents.log.filter')" />
      <IconButton :icon="Trash2" :size="14" :label="t('agents.log.clear')" :disabled="!mcp.log.length" @click="mcp.clear().catch(ui.fail)" />
    </header>
    <UiEmpty v-if="!mcp.log.length" fill :icon="Bot" :title="t('agents.log.empty')" :body="t('agents.log.emptyBody')" />
    <p v-else-if="!shown.length" class="p-5 text-center text-muted" role="status">{{ t("agents.log.noMatch") }}</p>
    <ul v-else class="min-h-0 flex-1 overflow-y-auto" data-test="agent-log">
      <li v-for="a in shown" :key="a.id" class="border-b border-line">
        <button type="button" class="flex w-full items-start gap-2.5 px-3 py-1.5 text-left hover:bg-hover focus-visible:-outline-offset-2" :aria-expanded="open === a.id" @click="open = open === a.id ? null : a.id">
          <span class="mt-0.5 grid size-6 shrink-0 place-items-center rounded-md" :class="CHANGES.has(a.action) ? 'bg-accent-soft text-accent' : 'bg-panel text-muted'">
            <component :is="ACTION_ICONS[a.action]" :size="14" aria-hidden="true" />
          </span>
          <span class="min-w-0 flex-1">
            <span class="flex min-w-0 items-center gap-1.5">
              <span class="shrink-0 font-medium">{{ t(`agents.log.action.${a.action}`) }}</span>
              <template v-if="a.target"><component :is="AREA_ICONS[a.area]" v-if="a.area" :size="12" class="shrink-0 text-faint" aria-hidden="true" /><span class="min-w-0 truncate text-muted">{{ a.target }}</span></template>
              <EnvBadge :env="a.production ? 'production' : 'none'" />
            </span>
            <span v-if="open !== a.id" class="block truncate font-mono text-xs text-muted">{{ a.detail || a.tool }}</span>
          </span>
          <span class="flex shrink-0 flex-col items-end text-xs text-faint">
            <span class="tabular-nums">{{ time.format(a.at) }}</span>
            <span class="flex items-center gap-1" :class="bad(a) ? 'text-danger' : a.outcome === 'waiting' && 'font-semibold text-accent'">
              <UiSpinner v-if="a.outcome === 'running'" /><Hourglass v-else-if="a.outcome === 'waiting'" :size="11" aria-hidden="true" /><Ban v-else-if="a.outcome === 'denied'" :size="11" aria-hidden="true" /><CircleAlert v-else-if="a.outcome === 'failed'" :size="11" aria-hidden="true" /><CircleSlash v-else-if="a.outcome === 'cancelled'" :size="11" aria-hidden="true" />
              <template v-if="a.outcome === 'done'"><span class="sr-only">{{ t("agents.log.outcome.done") }}</span><span class="tabular-nums">{{ took(a) }}</span></template><template v-else>{{ t(`agents.log.outcome.${a.outcome}`) }}</template>
            </span>
          </span>
        </button>
        <div v-if="open === a.id" class="selectable px-3 pb-2 pl-[46px] text-xs">
          <pre v-if="a.detail" class="max-h-60 overflow-auto whitespace-pre-wrap font-mono [overflow-wrap:anywhere]">{{ a.detail }}</pre>
          <p v-if="a.error" class="mt-1 text-danger [overflow-wrap:anywhere]">{{ a.error }}</p>
          <p class="mt-1 text-faint">{{ a.client }} · <span class="font-mono">{{ a.tool }}</span></p>
        </div>
      </li>
    </ul>
    <p v-if="mcp.log.length" class="shrink-0 border-t border-line bg-panel px-3 py-1 text-xs text-faint">{{ t("agents.log.memory") }}</p>
  </section>
</template>

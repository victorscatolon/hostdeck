<script setup lang="ts">
import { Play, Square } from "@lucide/vue";
import { computed, onBeforeUnmount, ref } from "vue";
import { useI18n } from "vue-i18n";
import AccessPanel from "@/components/agents/AccessPanel.vue";
import ActivityLog from "@/components/agents/ActivityLog.vue";
import InstallPanel from "@/components/agents/InstallPanel.vue";
import OptionsPanel from "@/components/agents/OptionsPanel.vue";
import SegmentedTabs from "@/components/api/fields/SegmentedTabs.vue";
import UiError from "@/components/ui/UiError.vue";
import UiSpinner from "@/components/ui/UiSpinner.vue";
import ViewPage from "@/components/ViewPage.vue";
import type { AppError } from "@/ipc/bindings/AppError";
import { toAppError } from "@/lib/errors";
import { useMcp } from "@/stores/mcp";
import { useTabs } from "@/stores/tabs";
import { useUi } from "@/stores/ui";

const props = defineProps<{ leafId: string; visible: boolean; active: boolean }>();
const { t } = useI18n();
const mcp = useMcp();
const ui = useUi();
const view = ref<"access" | "install" | "options">("access");
const views = computed(() => (["access", "install", "options"] as const).map((id) => ({ id, label: t(`agents.view.${id}`) })));
const running = computed(() => mcp.status?.running ?? false);

async function toggle() {
  try {
    await (running.value ? mcp.stop() : mcp.start());
  } catch (e) {
    const error = toAppError(e);
    if (error.code !== "conflict") return ui.fail(e);
    ui.toast("error", t("agents.portInUse", { port: error.detail ?? "" }), t("agents.portInUseBody"));
    view.value = "options";
  }
}
const failure = ref<AppError | null>(null);
async function load() {
  failure.value = null;
  await mcp.load().catch((e: unknown) => (failure.value = toAppError(e)));
}
if (!mcp.status) void load();

const page = ref<HTMLElement | null>(null);
onBeforeUnmount(useTabs().register(props.leafId, { focus: () => page.value?.querySelector<HTMLElement>("[role=tab][tabindex='0']")?.focus() }));
</script>
<template>
  <ViewPage :title="t('agents.title')" flush>
    <template #start>
      <div class="flex min-w-0 items-center gap-2" role="status">
        <span class="size-2 shrink-0 rounded-full" :class="running ? 'bg-accent' : 'border border-edge'" aria-hidden="true" />
        <span class="min-w-0 truncate">{{ running ? t("agents.on", { address: `127.0.0.1:${mcp.status?.port}` }) : t("agents.off") }}</span>
      </div>
      <SegmentedTabs v-model="view" :items="views" :label="t('agents.views')" />
    </template>
    <template #actions>
      <button type="button" class="btn" :class="!running && 'btn-primary'" :disabled="mcp.busy || !mcp.status" @click="toggle">
        <UiSpinner v-if="mcp.busy" /><Square v-else-if="running" :size="13" aria-hidden="true" /><Play v-else :size="13" aria-hidden="true" />{{ t(running ? "agents.stop" : mcp.busy ? "agents.starting" : "agents.start") }}
      </button>
    </template>
    <UiError v-if="failure && !mcp.status" :error="failure" @retry="load" />
    <p v-else-if="!mcp.status || !mcp.config" class="flex items-center gap-2 p-5 text-muted" role="status"><UiSpinner />{{ t("common.loading") }}</p>
    <div v-else ref="page" class="flex min-h-0 flex-1 flex-col @[980px]:flex-row">
      <div class="min-h-0 min-w-0 flex-[3] overflow-y-auto px-4 pb-10 pt-4">
        <AccessPanel v-if="view === 'access'" :config="mcp.config" />
        <InstallPanel v-else-if="view === 'install'" :status="mcp.status" />
        <OptionsPanel v-else :config="mcp.config" />
      </div>
      <ActivityLog class="min-w-0 flex-[2] border-line @max-[980px]:border-t @[980px]:border-l" />
    </div>
  </ViewPage>
</template>

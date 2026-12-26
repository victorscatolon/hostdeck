<script setup lang="ts">
import { ExternalLink } from "@lucide/vue";
import { openUrl } from "@tauri-apps/plugin-opener";
import { computed, onBeforeUnmount, ref } from "vue";
import { useI18n } from "vue-i18n";
import ViewSection from "@/components/ViewSection.vue";
import type { McpStatus } from "@/ipc/bindings/McpStatus";
import { mcpToken } from "@/ipc/commands";
import { clientsFor, systemOf } from "@/lib/agents/clients";
import { useUi } from "@/stores/ui";
import CodeSnippet from "./CodeSnippet.vue";

const props = defineProps<{ status: McpStatus }>();
const { t } = useI18n();
const ui = useUi();
const clients = computed(() => clientsFor(props.status, systemOf(navigator.userAgent)));
const picked = ref("claudeCode");
const client = computed(() => clients.value.find((c) => c.id === picked.value) ?? clients.value[0]);
const nameOf = (c: { id: string; name?: string }) => c.name ?? t(`agents.install.${c.id as "web" | "other"}`);

const token = ref<string | null>(null);
let gone = false;
onBeforeUnmount(() => (gone = true));
async function show(reset = false) {
  if (reset && !(await ui.confirm({ title: t("agents.install.resetTitle"), body: t("agents.install.resetBody"), confirmLabel: t("agents.install.resetToken"), danger: true }))) return;
  try {
    const value = await mcpToken(reset);
    if (gone) return;
    token.value = value;
    if (reset) ui.ok(t("agents.install.resetDone"));
  } catch (e) {
    ui.fail(e);
  }
}
</script>
<template>
  <div>
    <p class="mb-3 max-w-[68ch] text-pretty text-muted">{{ t("agents.install.intro") }}</p>
    <div class="mb-4 flex flex-wrap gap-1.5" role="group" :aria-label="t('agents.install.program')">
      <button v-for="c in clients" :key="c.id" type="button" class="btn" :class="c.id === client.id && 'border-accent! bg-accent-soft!'" :aria-pressed="c.id === client.id" @click="picked = c.id">{{ nameOf(c) }}</button>
    </div>
    <ViewSection :title="nameOf(client)">
      <ol class="flex max-w-[760px] flex-col gap-4">
        <li v-for="(step, i) in client.steps" :key="`${client.id}${i}`" class="flex gap-3">
          <span class="grid size-5 shrink-0 place-items-center rounded-full border border-edge text-xs tabular-nums text-muted" aria-hidden="true">{{ i + 1 }}</span>
          <div class="min-w-0 flex-1">
            <p class="text-pretty">{{ t(`agents.install.step.${step.text}`) }}</p>
            <CodeSnippet v-if="step.code" class="mt-1.5" :code="step.code" />
            <p v-if="step.merge" class="mt-1 text-xs text-faint">{{ t("agents.install.orAdd") }}</p>
            <div v-if="step.links" class="mt-1.5 flex flex-wrap gap-2">
              <button v-for="l in step.links" :key="l.url" type="button" class="btn" @click="openUrl(l.url).catch(ui.fail)"><ExternalLink :size="13" aria-hidden="true" />{{ t(`agents.install.${l.label}`) }}</button>
            </div>
          </div>
        </li>
      </ol>
    </ViewSection>
    <ViewSection :title="t('agents.install.http')" :body="t('agents.install.httpBody')">
      <dl class="grid max-w-[760px] grid-cols-[auto_1fr] items-start gap-x-4 gap-y-2">
        <dt class="pt-1.5 text-muted">{{ t("agents.install.address") }}</dt>
        <dd><CodeSnippet :code="`http://127.0.0.1:${status.port}/mcp`" /></dd>
        <dt class="pt-1.5 text-muted">{{ t("agents.install.token") }}</dt>
        <dd>
          <CodeSnippet v-if="token" class="mb-1.5" :code="`Bearer ${token}`" />
          <div class="flex flex-wrap gap-2">
            <button type="button" class="btn" @click="token ? (token = null) : show()">{{ t(token ? "agents.install.hideToken" : "agents.install.showToken") }}</button>
            <button type="button" class="btn" @click="show(true)">{{ t("agents.install.resetToken") }}</button>
          </div>
          <p class="mt-1.5 text-xs text-faint">{{ t("agents.install.header", { header: "Authorization" }) }}</p>
        </dd>
      </dl>
    </ViewSection>
  </div>
</template>

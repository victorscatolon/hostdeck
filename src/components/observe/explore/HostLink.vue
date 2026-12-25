<script setup lang="ts">
import { Database, Folder, Link2, Server, SquareTerminal } from "@lucide/vue";
import { computed, ref } from "vue";
import { useI18n } from "vue-i18n";
import EnvBadge from "@/components/EnvBadge.vue";
import StateDot from "@/components/StateDot.vue";
import UiMenu from "@/components/ui/UiMenu.vue";
import type { SourceRef } from "@/ipc/bindings/SourceRef";
import { openDatabase, openFiles, openTerminal } from "@/lib/actions";
import { hostAddress, isSsh } from "@/lib/host";
import { findLink } from "@/lib/observe/explore";
import { linkService } from "@/lib/observe/explore-links";
import { useConnections } from "@/stores/connections";
import { useEntities } from "@/stores/entities";
import { useUi } from "@/stores/ui";

/** Server where the application runs, with its terminal, files and databases. */
const props = defineProps<{ source: SourceRef; service: string; name?: string; environment?: string }>();
const { t } = useI18n();
const entities = useEntities();
const connections = useConnections();
const ui = useUi();
/** Without an application there is nothing to save the choice in. */
const picked = ref<string | null>(null);
const link = computed(() => findLink(entities.lists.serviceLink, props.source, props.service, props.environment));
const hostId = computed(() => (props.source.type === "host" ? props.source.hostId : (link.value?.hostId ?? picked.value)));
const host = computed(() => (hostId.value ? entities.hostById.get(hostId.value) : undefined));
const dbs = computed(() => (host.value ? (entities.dbsByHost.get(host.value.id) ?? []) : []));
const dbItems = computed(() => dbs.value.map((d) => ({ label: d.name, icon: Database, run: () => void openDatabase(d.id) })));

function choose() {
  const none = "-";
  const items = entities.lists.host.map((h) => ({ id: h.id, label: h.name, detail: hostAddress(h, entities.userOf(h)) }));
  if (host.value) items.unshift({ id: none, label: t("observe.explore.unlink"), detail: "" });
  ui.open("notesPick", {
    title: props.service ? t("observe.explore.linkTitle", { name: props.name || props.service }) : t("observe.explore.chooseHost"),
    items,
    resolve: (id) => {
      if (!id) return;
      const chosen = id === none ? null : id;
      picked.value = chosen;
      if (props.source.type === "source" && props.service) void linkService(props.source.sourceId, props.service, props.environment ?? "", { hostId: chosen, name: props.name }).catch(ui.fail);
    },
  });
}
</script>
<template>
  <div class="flex min-w-0 flex-wrap items-center gap-1.5">
    <template v-if="host">
      <span class="flex min-w-0 items-center gap-1.5 pr-1">
        <Server :size="14" class="shrink-0 text-muted" aria-hidden="true" />
        <StateDot :state="connections.stateOf(host.id)" />
        <span class="truncate font-medium">{{ host.name }}</span>
        <EnvBadge :env="host.environment" />
      </span>
      <button v-if="isSsh(host)" type="button" class="btn" :aria-label="t('host.terminalOf', { name: host.name })" @click="openTerminal(host.id)"><SquareTerminal :size="14" aria-hidden="true" />{{ t("deck.terminal") }}</button>
      <button type="button" class="btn" :aria-label="t('host.filesOf', { name: host.name })" @click="openFiles(host.id)"><Folder :size="14" aria-hidden="true" />{{ t("deck.files") }}</button>
      <button v-if="dbs.length === 1" type="button" class="btn" :title="dbs[0].name" :aria-label="t('host.databaseOf', { name: host.name })" @click="openDatabase(dbs[0].id)"><Database :size="14" aria-hidden="true" />{{ t("deck.database") }}</button>
      <UiMenu v-else-if="dbs.length" :items="dbItems"><button type="button" class="btn" :aria-label="t('host.databaseOf', { name: host.name })"><Database :size="14" aria-hidden="true" />{{ t("deck.database") }}</button></UiMenu>
      <button v-if="source.type !== 'host'" type="button" class="btn btn-quiet" @click="choose">{{ t("observe.explore.changeHost") }}</button>
    </template>
    <button v-else type="button" class="btn" :disabled="!entities.lists.host.length" @click="choose"><Link2 :size="14" aria-hidden="true" />{{ t("observe.explore.linkHost") }}</button>
  </div>
</template>

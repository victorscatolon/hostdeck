<script setup lang="ts">
import { Check, GitBranch, Pencil, Plus, SquareTerminal, Trash2 } from "@lucide/vue";
import { computed, onMounted, ref } from "vue";
import { useI18n } from "vue-i18n";
import { isAndroid } from "@/lib/platform";
import IconButton from "@/components/ui/IconButton.vue";
import UiSpinner from "@/components/ui/UiSpinner.vue";
import ViewPage from "@/components/ViewPage.vue";
import ViewSection from "@/components/ViewSection.vue";
import type { TerminalProfile } from "@/ipc/bindings/TerminalProfile";
import { deleteRemote, editRemote, openConnection, openLocalTerminal } from "@/lib/actions";
import { displayCombo } from "@/lib/combo";
import { newProfile, newTerminalConnection } from "@/lib/defaults";
import { leaves } from "@/lib/layout";
import { dbAddress, paneInfo } from "@/lib/pane-info";
import { connectionAddress, connectionIcon, remoteItems } from "@/lib/remote";
import EnvBadge from "@/components/EnvBadge.vue";
import { useEntities } from "@/stores/entities";
import { useKeymap } from "@/stores/keymap";
import { usePrefs } from "@/stores/prefs";
import { useTabs } from "@/stores/tabs";
import { useTerminals } from "@/stores/terminals";
import { useUi } from "@/stores/ui";

const { t } = useI18n();
const terminals = useTerminals();
const tabs = useTabs();
const prefs = usePrefs();
const keymap = useKeymap();
const ui = useUi();
const entities = useEntities();
const connections = computed(() => remoteItems([], entities.lists.terminalConnection).flatMap((item) => (item.kind === "connection" ? [{ item, value: item.value }] : [])));
const through = (hostId: string | null) => (hostId ? entities.hostById.get(hostId)?.name : undefined);
const searching = ref(true);
// A shell installed since the last time shows up here.
onMounted(() =>
  terminals
    .loadShells()
    .catch(ui.fail)
    .finally(() => (searching.value = false)),
);

const isDefault = (id: string) => (prefs.value.terminalDefault || terminals.shells?.[0]?.id) === id;
const setDefault = (id: string) => prefs.update({ terminalDefault: id }).catch(ui.fail);
const shellOf = (p: TerminalProfile) => (p.shell ? (terminals.nameOf(p.shell) ?? t("profile.missingShell", { name: p.shell })) : t("profile.defaultShell"));
const details = (p: TerminalProfile) => [shellOf(p), p.cwd, p.startupCommand].filter(Boolean).join(" · ");
const open = computed(() =>
  tabs.tabs.flatMap((tab) =>
    leaves(tab.root)
      .filter((l) => l.pane.kind === "terminal")
      .map((l) => ({ id: l.id, info: paneInfo(l.pane, l.id), live: terminals.live.get(l.id) })),
  ),
);
async function remove(p: TerminalProfile) {
  if (await ui.confirm({ title: t("profile.deleteTitle", { name: p.name }), body: t("common.cannotUndo"), confirmLabel: t("common.delete"), danger: true })) await terminals.removeProfile(p.id).catch(ui.fail);
}
</script>
<template>
  <ViewPage :title="t('nav.terminals')" :body="t('profile.pageBody')">
    <template #actions>
      <button v-if="!isAndroid" type="button" class="btn" @click="ui.open('profile', { value: newProfile() })"><Plus :size="14" aria-hidden="true" />{{ t("profile.new") }}</button>
      <button type="button" class="btn" @click="ui.open('terminalConnection', { value: newTerminalConnection() })"><Plus :size="14" aria-hidden="true" />{{ t("remote.newConnection") }}</button>
      <button v-if="!isAndroid" type="button" class="btn btn-primary" :title="displayCombo(keymap.combos.localTerminal)" @click="openLocalTerminal()"><SquareTerminal :size="14" aria-hidden="true" />{{ t("actions.localTerminal") }}</button>
    </template>
    <ViewSection v-if="terminals.profiles.length && !isAndroid" :title="t('profile.saved')">
      <ul class="border-t border-line">
        <li v-for="p in terminals.profiles" :key="p.id" class="flex min-h-11 items-center gap-2 border-b border-line py-1.5">
          <button type="button" class="min-w-0 flex-1 rounded-sm px-1.5 py-1 text-left hover:bg-hover" @click="openLocalTerminal(p.id)">
            <span class="block truncate font-medium">{{ p.name }}</span>
            <span class="block truncate text-xs text-muted">{{ details(p) }}</span>
          </button>
          <span v-if="isDefault(p.id)" class="flex items-center gap-1 text-xs text-muted"><Check :size="13" aria-hidden="true" />{{ t("profile.default") }}</span>
          <button v-else type="button" class="btn btn-quiet h-6! text-xs" @click="setDefault(p.id)">{{ t("profile.makeDefault") }}</button>
          <IconButton :icon="Pencil" :size="14" :label="t('profile.editNamed', { name: p.name })" @click="ui.open('profile', { value: p })" />
          <IconButton :icon="Trash2" :size="14" :label="t('profile.deleteNamed', { name: p.name })" @click="remove(p)" />
        </li>
      </ul>
    </ViewSection>
    <ViewSection v-if="connections.length" :title="t('remote.connection.saved')">
      <ul class="border-t border-line">
        <li v-for="c in connections" :key="c.value.id" class="flex min-h-11 items-center gap-2 border-b border-line py-1.5">
          <button type="button" class="flex min-w-0 flex-1 items-center gap-2.5 rounded-sm px-1.5 py-1 text-left hover:bg-hover" @click="openConnection(c.value.id)">
            <component :is="connectionIcon(c.value)" :size="15" :stroke-width="1.75" class="shrink-0 text-muted" aria-hidden="true" />
            <span class="min-w-0">
              <span class="block truncate font-medium">{{ c.value.name }}</span>
              <span class="block truncate font-mono text-xs text-muted">{{ t(`remote.connection.kind.${c.value.kind}`) }} · {{ dbAddress(connectionAddress(c.value), through(c.value.hostId)) }}</span>
            </span>
          </button>
          <EnvBadge :env="entities.envThrough(c.value)" />
          <IconButton :icon="Pencil" :size="14" :label="t('remote.connection.editNamed', { name: c.value.name })" @click="editRemote(c.item)" />
          <IconButton :icon="Trash2" :size="14" :label="t('remote.connection.deleteNamed', { name: c.value.name })" @click="deleteRemote(c.item)" />
        </li>
      </ul>
    </ViewSection>
    <ViewSection v-if="!isAndroid" :title="t('profile.shells')">
      <p v-if="searching && !terminals.shells" role="status" class="flex items-center gap-2 py-2 text-muted"><UiSpinner />{{ t("profile.searching") }}</p>
      <ul v-else class="border-t border-line">
        <li v-for="s in terminals.shells" :key="s.id" class="flex min-h-11 items-center gap-2 border-b border-line py-1.5">
          <button type="button" class="min-w-0 flex-1 rounded-sm px-1.5 py-1 text-left hover:bg-hover" @click="openLocalTerminal(s.id)">
            <span class="block truncate font-medium">{{ s.name }}</span>
            <span class="block truncate font-mono text-xs text-muted">{{ s.distro ? t("profile.wsl") : s.program }}</span>
          </button>
          <span v-if="isDefault(s.id)" class="flex items-center gap-1 text-xs text-muted"><Check :size="13" aria-hidden="true" />{{ t("profile.default") }}</span>
          <button v-else type="button" class="btn btn-quiet h-6! text-xs" @click="setDefault(s.id)">{{ t("profile.makeDefault") }}</button>
        </li>
      </ul>
    </ViewSection>
    <ViewSection v-if="open.length" :title="t('profile.open')">
      <ul class="border-t border-line">
        <li v-for="o in open" :key="o.id" class="border-b border-line">
          <button type="button" class="flex w-full items-center gap-3 rounded-sm px-1.5 py-2 text-left hover:bg-hover" @click="tabs.focusLeaf(o.id, true)">
            <span class="shrink-0 font-medium">{{ o.info.title }}</span>
            <span class="min-w-0 flex-1 truncate font-mono text-xs text-muted">{{ o.live?.running ?? o.live?.cwd ?? o.info.subtitle }}</span>
            <span v-if="o.live?.branch" class="flex shrink-0 items-center gap-1 text-xs text-muted"><GitBranch :size="12" aria-hidden="true" />{{ o.live.branch }}</span>
            <span v-if="o.live?.running" class="shrink-0 text-xs text-accent">{{ t("blocks.running") }}</span>
          </button>
        </li>
      </ul>
    </ViewSection>
  </ViewPage>
</template>

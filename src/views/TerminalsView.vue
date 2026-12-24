<script setup lang="ts">
import { Check, GitBranch, Pencil, Plus, SquareTerminal, Trash2 } from "@lucide/vue";
import { computed, onMounted, ref } from "vue";
import { useI18n } from "vue-i18n";
import IconButton from "@/components/ui/IconButton.vue";
import UiSpinner from "@/components/ui/UiSpinner.vue";
import ViewPage from "@/components/ViewPage.vue";
import type { TerminalProfile } from "@/ipc/bindings/TerminalProfile";
import { openLocalTerminal } from "@/lib/actions";
import { displayCombo } from "@/lib/combo";
import { newProfile } from "@/lib/defaults";
import { leaves } from "@/lib/layout";
import { paneInfo } from "@/lib/pane-info";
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
  <ViewPage :title="t('nav.terminals')" :body="t('profile.pageBody')" :width="820">
    <template #actions>
      <button type="button" class="btn" @click="ui.open('profile', { value: newProfile() })"><Plus :size="14" aria-hidden="true" />{{ t("profile.new") }}</button>
      <button type="button" class="btn btn-primary" :title="displayCombo(keymap.combos.localTerminal)" @click="openLocalTerminal()"><SquareTerminal :size="14" aria-hidden="true" />{{ t("actions.localTerminal") }}</button>
    </template>
    <section v-if="terminals.profiles.length" class="mb-7">
      <h2 class="mb-2 font-semibold">{{ t("profile.saved") }}</h2>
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
    </section>
    <section class="mb-7">
      <h2 class="mb-2 font-semibold">{{ t("profile.shells") }}</h2>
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
    </section>
    <section v-if="open.length">
      <h2 class="mb-2 font-semibold">{{ t("profile.open") }}</h2>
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
    </section>
  </ViewPage>
</template>

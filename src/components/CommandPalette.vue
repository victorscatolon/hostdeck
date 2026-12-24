<script setup lang="ts">
import { Command, Database, FileCode, KeySquare, LayoutGrid, Plus, ScrollText, Server, SquareTerminal } from "@lucide/vue";
import { DialogContent, DialogDescription, DialogOverlay, DialogPortal, DialogRoot, DialogTitle } from "reka-ui";
import { computed, nextTick, ref, watch, type Component } from "vue";
import { useI18n } from "vue-i18n";
import type { DbDriver } from "@/ipc/bindings/DbDriver";
import type { Environment } from "@/ipc/bindings/Environment";
import { openDatabase, openFiles, openHost, openLocalTerminal, profileMenu, toggleSyncInput } from "@/lib/actions";
import { displayCombo, isMac } from "@/lib/combo";
import { copyValue, credentialText, projectPaths } from "@/lib/credentials";
import { newCredential, newDb, newForward, newGroup, newHost, newIdentity, newProfile, newSnippet } from "@/lib/defaults";
import { hostAddress } from "@/lib/host";
import { score } from "@/lib/fuzzy";
import { openWorkspace, saveWorkspace } from "@/lib/workspaces";
import { useEntities } from "@/stores/entities";
import { useKeymap, type ActionId } from "@/stores/keymap";
import { useTabs } from "@/stores/tabs";
import { useUi } from "@/stores/ui";
import { useVault } from "@/stores/vault";
import BrandIcon from "./BrandIcon.vue";
import EnvBadge from "./EnvBadge.vue";

const ui = useUi();
const entities = useEntities();
const tabs = useTabs();
const keymap = useKeymap();
const vault = useVault();
const { t } = useI18n();

interface Entry {
  id: string;
  /** Logo shown instead of the icon. */
  brand?: { os?: string | null; driver?: DbDriver };
  type: "host" | "database" | "credential" | "snippet" | "query" | "workspace" | "action";
  icon: Component;
  title: string;
  detail: string;
  search: string;
  env?: Environment;
  shortcut?: string;
  run: () => unknown;
  /** Mod+Enter and Alt+Enter: files and database of the host; Mod+Enter edits a credential. */
  mod?: () => unknown;
  /** What Enter does, for the footer. */
  hint?: string;
  alt?: () => unknown;
}
const text = ref("");
const index = ref(0);
const list = ref<HTMLElement | null>(null);

const action = (id: string, title: string, run: () => unknown, key?: ActionId, icon: Component = Command): Entry => ({
  id: `a:${id}`,
  type: "action",
  icon,
  title,
  detail: "",
  search: title,
  shortcut: key && displayCombo(keymap.combos[key]),
  run,
});
const projects = computed(() => projectPaths(entities.lists.group));
const entries = computed<Entry[]>(() => [
  ...entities.lists.host.map((h): Entry => {
    const db = entities.dbsByHost.get(h.id)?.[0];
    return {
      id: `h:${h.id}`,
      type: "host",
      icon: Server,
      brand: { os: h.os },
      title: h.name,
      detail: hostAddress(h, entities.userOf(h)),
      search: `${h.name} ${h.address} ${entities.userOf(h)} ${h.tags.join(" ")}`,
      env: h.environment,
      run: () => openHost(h),
      mod: () => openFiles(h.id),
      alt: db && (() => openDatabase(db.id)),
    };
  }),
  ...entities.lists.dbConnection.map((d): Entry => ({
    id: `d:${d.id}`,
    type: "database",
    icon: Database,
    brand: { driver: d.driver },
    title: d.name,
    detail: t(`db.driver.${d.driver}`),
    search: `${d.name} ${d.database ?? ""} ${d.driver} ${d.tags.join(" ")}`,
    env: entities.dbEnv(d.id),
    run: () => openDatabase(d.id),
  })),
  ...entities.lists.credential.map((c): Entry => {
    const project = projects.value.get(c.groupId ?? "");
    const { secretId } = c;
    const edit = () => ui.open("credential", { value: c });
    return {
      id: `c:${c.id}`,
      type: "credential",
      icon: KeySquare,
      title: c.name,
      detail: [project, c.username].filter(Boolean).join(" · "),
      search: credentialText(c, project),
      // Without a main value there is nothing to copy.
      hint: secretId ? t("credential.copyShort") : t("common.edit"),
      run: secretId ? () => copyValue(secretId) : edit,
      mod: secretId ? edit : undefined,
    };
  }),
  ...entities.lists.snippet.map((s): Entry => ({
    id: `s:${s.id}`,
    type: "snippet",
    icon: ScrollText,
    title: s.name,
    detail: s.body.split("\n")[0],
    search: `${s.name} ${s.description} ${s.tags.join(" ")}`,
    run: () => ui.open("runSnippet", { snippet: s, hostIds: [] }),
  })),
  ...entities.lists.savedQuery
    .filter((q) => q.connectionId && entities.dbById.has(q.connectionId))
    .map((q): Entry => ({
      id: `q:${q.id}`,
      type: "query",
      icon: FileCode,
      title: q.name,
      detail: entities.dbById.get(q.connectionId!)!.name,
      search: `${q.name} ${q.tags.join(" ")}`,
      env: entities.dbEnv(q.connectionId!),
      run: () => tabs.open({ kind: "database", connectionId: q.connectionId!, queries: [{ title: q.name, sql: q.sql, savedQueryId: q.id }] }),
    })),
  ...entities.lists.workspace.map((w): Entry => ({
    id: `w:${w.id}`,
    type: "workspace",
    icon: LayoutGrid,
    title: w.name,
    detail: "",
    search: w.name,
    run: () => openWorkspace(w),
  })),
  action("localTerminal", t("actions.localTerminal"), () => openLocalTerminal(), "localTerminal"),
  ...profileMenu().filter((m) => m.run).map((m) => action(`profile:${m.label}`, t("profile.openNamed", { name: m.label }), m.run!, undefined, SquareTerminal)),
  action("newProfile", t("profile.new"), () => ui.open("profile", { value: newProfile() }), undefined, Plus),
  action("reopenTab", t("actions.reopenTab"), tabs.reopen, "reopenTab"),
  action("syncInput", t("actions.syncInput"), toggleSyncInput, "syncInput"),
  action("newHost", t("host.new"), () => ui.open("host", { value: newHost() }), "newHost", Plus),
  action("newDb", t("db.new"), () => ui.open("database", { value: newDb() }), undefined, Plus),
  action("newGroup", t("group.new"), () => ui.open("group", { value: newGroup() }), undefined, Plus),
  action("newCredential", t("credential.new"), () => ui.open("credential", { value: newCredential() }), undefined, Plus),
  action("newProject", t("project.new"), () => ui.open("group", { value: newGroup("credential") }), undefined, Plus),
  action("newIdentity", t("identity.new"), () => ui.open("identity", { value: newIdentity() }), undefined, Plus),
  action("newForward", t("tunnel.new"), () => ui.open("forward", { value: newForward() }), undefined, Plus),
  action("newSnippet", t("snippet.new"), () => ui.open("snippet", { value: newSnippet() }), undefined, Plus),
  action("import", t("sshImport.title"), () => ui.open("sshImport", {})),
  ...(["winscp", "dbeaver", "dotenv", "bitwarden", "onepassword"] as const).map((source) => action(`import:${source}`, t("import.title", { name: t(`import.${source}.name`) }), () => ui.open("import", { source }))),
  action("saveWorkspace", t("workspaces.saveCurrent"), async () => {
    const name = await ui.prompt({ title: t("workspaces.saveCurrent"), label: t("common.name") });
    if (name) await saveWorkspace(name);
  }),
  ...(["terminals", "tunnels", "snippets", "credentials", "identities", "sync"] as const).map((k) => action(k, t("actions.goTo", { name: t(`nav.${k}`) }), () => tabs.openSingleton(k))),
  action("settings", t("actions.openSettings"), () => tabs.openSingleton("settings"), "openSettings"),
  action("transfers", t("actions.toggleTransfers"), () => (ui.dockOpen = !ui.dockOpen), "toggleTransfers"),
  action("sidebar", t("actions.toggleSidebar"), ui.toggleSidebar, "toggleSidebar"),
  action("lock", t("actions.lock"), vault.lock, "lock"),
]);
const results = computed(() => {
  if (!text.value.trim()) return entries.value.slice(0, 60);
  return entries.value
    .map((e) => ({ e, s: score(text.value, e.search) }))
    .filter((x) => x.s > 0)
    .sort((a, b) => b.s - a.s)
    .slice(0, 60)
    .map((x) => x.e);
});
watch(text, () => (index.value = 0));
watch(index, async () => {
  await nextTick();
  list.value?.querySelector('[aria-selected="true"]')?.scrollIntoView({ block: "nearest" });
});
function pick(e: Entry | undefined, how: "run" | "mod" | "alt" = "run") {
  const fn = e?.[how] ?? e?.run;
  if (!fn) return;
  ui.paletteOpen = false;
  // After the dialog gives the focus back, so that the destination does not lose it.
  setTimeout(() => void fn(), 0);
}
function onKey(e: KeyboardEvent) {
  const n = results.value.length;
  if (e.key === "ArrowDown") index.value = n ? (index.value + 1) % n : 0;
  else if (e.key === "ArrowUp") index.value = n ? (index.value - 1 + n) % n : 0;
  else if (e.key === "Enter") pick(results.value[index.value], (isMac ? e.metaKey : e.ctrlKey) ? "mod" : e.altKey ? "alt" : "run");
  else return;
  e.preventDefault();
}
const selected = computed(() => results.value[index.value]);
</script>
<template>
  <DialogRoot :open="true" @update:open="(o) => !o && (ui.paletteOpen = false)">
    <DialogPortal>
      <DialogOverlay class="fixed inset-0 z-40 bg-black/35" />
      <DialogContent class="fixed left-1/2 top-[12vh] z-50 flex max-h-[62vh] w-[620px] max-w-[94vw] -translate-x-1/2 flex-col overflow-hidden rounded-lg border border-line bg-raised shadow-pop">
        <DialogTitle class="sr-only">{{ t("actions.palette") }}</DialogTitle>
        <DialogDescription class="sr-only">{{ t("palette.placeholder") }}</DialogDescription>
        <input
          v-model="text"
          type="text"
          role="combobox"
          aria-expanded="true"
          aria-controls="palette-list"
          :aria-activedescendant="selected ? `p-${index}` : undefined"
          :aria-label="t('palette.placeholder')"
          :placeholder="t('palette.placeholder')"
          class="h-11 shrink-0 border-b border-line bg-transparent px-4 text-base outline-none"
          @keydown="onKey"
        />
        <ul id="palette-list" ref="list" role="listbox" class="min-h-0 flex-1 overflow-y-auto p-1.5" :aria-label="t('actions.palette')">
          <li
            v-for="(e, i) in results"
            :id="`p-${i}`"
            :key="e.id"
            role="option"
            :aria-selected="i === index"
            class="flex h-8 items-center gap-2.5 rounded-md px-2.5"
            :class="i === index && 'bg-accent-soft'"
            @pointermove="index = i"
            @click="pick(e)"
          >
            <BrandIcon v-if="e.brand" v-bind="e.brand" />
            <component :is="e.icon" v-else :size="15" :stroke-width="1.75" class="shrink-0 text-muted" aria-hidden="true" />
            <span class="max-w-[60%] shrink-0 truncate">{{ e.title }}</span>
            <EnvBadge v-if="e.env" :env="e.env" />
            <span class="min-w-0 flex-1 truncate font-mono text-xs text-muted">{{ e.detail }}</span>
            <span v-if="e.shortcut" class="kbd">{{ e.shortcut }}</span>
            <span v-else-if="e.type !== 'action'" class="text-xs text-faint">{{ t(`palette.type.${e.type}`) }}</span>
          </li>
          <li v-if="!results.length" class="px-3 py-6 text-muted">{{ t("palette.nothing", { text }) }}</li>
        </ul>
        <footer v-if="selected?.type === 'host'" class="flex gap-4 border-t border-line px-4 py-1.5 text-xs text-muted">
          <span><span class="kbd">Enter</span> {{ t("deck.terminal") }}</span>
          <span><span class="kbd">{{ displayCombo("Mod+Enter") }}</span> {{ t("deck.files") }}</span>
          <span v-if="selected.alt"><span class="kbd">{{ displayCombo("Alt+Enter") }}</span> {{ t("deck.database") }}</span>
        </footer>
        <footer v-else-if="selected?.type === 'credential'" class="flex gap-4 border-t border-line px-4 py-1.5 text-xs text-muted">
          <span><span class="kbd">Enter</span> {{ selected.hint }}</span>
          <span v-if="selected.mod"><span class="kbd">{{ displayCombo("Mod+Enter") }}</span> {{ t("common.edit") }}</span>
        </footer>
      </DialogContent>
    </DialogPortal>
  </DialogRoot>
</template>
<style scoped>
input:focus-visible {
  outline: none;
}
</style>

<script setup lang="ts">
import { Activity, Box, Braces, ChartLine, Cloud, Cog, Command, Database, FileCode, FileInput, FilePlus, KeySquare, LayoutDashboard, LayoutGrid, NotebookText, Plus, ScrollText, Search, Server, Shapes, SquareKanban, SquareTerminal, Table2 } from "@lucide/vue";
import { DialogContent, DialogDescription, DialogOverlay, DialogPortal, DialogRoot, DialogTitle } from "reka-ui";
import { computed, nextTick, ref, shallowRef, watch, type Component } from "vue";
import { useI18n } from "vue-i18n";
import type { ApiSearchHit } from "@/ipc/bindings/ApiSearchHit";
import type { DbDriver } from "@/ipc/bindings/DbDriver";
import type { Environment } from "@/ipc/bindings/Environment";
import { apiSearch } from "@/ipc/commands";
import type { FoundResource } from "@/ipc/bindings/FoundResource";
import { newRemoteItems, openDatabase, openFiles, openHost, openLocalTerminal, openRemote, profileMenu, toggleSyncInput } from "@/lib/actions";
import { newCollection, newRequest, openApi, openLinkedFolder, openRequest, openRunner } from "@/lib/api/collections/actions";
import { methodLabel } from "@/lib/api/method";
import { openBoard } from "@/lib/boards/accounts";
import { cardKey, openFound, useCardSearch } from "@/lib/boards/found";
import { displayCombo, isMac } from "@/lib/combo";
import { copyValue, credentialText, projectPaths } from "@/lib/credentials";
import { newCredential, newDb, newForward, newGroup, newHost, newIdentity, newProfile, newSnippet } from "@/lib/defaults";
import { hostAddress } from "@/lib/host";
import { score } from "@/lib/fuzzy";
import { IMPORT_SOURCES } from "@/lib/import-sources";
import { NAV_PAGES, pageAvailable } from "@/lib/nav";
import { isAndroid } from "@/lib/platform";
import { dbAddress } from "@/lib/pane-info";
import { remoteAddress, remoteIcon, remoteItems } from "@/lib/remote";
import { createNamed, insertTemplate, newBase, newCanvas, newFolder, newNote, newNotebook, openDaily, openGraph, openNote, activeNote, randomNote, searchNotes, uniqueNote } from "@/lib/notes/actions";
import { openDashboard } from "@/lib/observe/dashboards";
import { environmentOf } from "@/lib/observe/explore";
import { openExplore } from "@/lib/observe/explore-links";
import { openWeb } from "@/lib/observe/explore-query";
import { foundKey, mergeFound, MIN_TEXT, useSourceSearch } from "@/lib/observe/search";
import { sourceEnv, sourceName } from "@/lib/observe/sources";
import { openWorkspace, saveWorkspace } from "@/lib/workspaces";
import { useApi } from "@/stores/api";
import { useEntities } from "@/stores/entities";
import { useKeymap, type ActionId } from "@/stores/keymap";
import { useNotes } from "@/stores/notes";
import { useTabs } from "@/stores/tabs";
import { useUi } from "@/stores/ui";
import { useVault } from "@/stores/vault";
import BrandIcon from "./BrandIcon.vue";
import EnvBadge from "./EnvBadge.vue";
import UiSpinner from "./ui/UiSpinner.vue";

const ui = useUi();
const entities = useEntities();
const api = useApi();
const tabs = useTabs();
const keymap = useKeymap();
const vault = useVault();
const notes = useNotes();
const { t } = useI18n();

interface Entry {
  id: string;
  /** Logo shown instead of the icon. */
  brand?: { os?: string | null; driver?: DbDriver };
  type: "host" | "database" | "credential" | "snippet" | "query" | "workspace" | "note" | "desktop" | "connection" | "collection" | "request" | "dashboard" | "application" | "container" | "unit" | "resource" | "board" | "card" | "action";
  icon: Component;
  title: string;
  detail: string;
  search: string;
  /** What else finds it, worth less than the name. */
  also?: string;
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
const onlyNotes = computed(() => ui.paletteScope === "notes");
const NOTE_ICONS = { markdown: NotebookText, canvas: Shapes, base: Table2 };
const noteEntries = computed<Entry[]>(() => {
  const many = notes.notebooks.length > 1;
  return [...notes.noteById.values()]
    .filter((n) => n.trashedAt === null)
    .sort((a, b) => b.updatedAt - a.updatedAt)
    .map((n): Entry => ({
      id: `n:${n.id}`,
      type: "note",
      icon: NOTE_ICONS[n.format],
      title: n.name,
      detail: [...(many ? [notes.notebooks.find((b) => b.id === n.notebookId)?.name] : []), ...n.path.split("/").slice(0, -1)].join(" / "),
      search: n.name,
      also: [...n.aliases, n.path].join(" "),
      run: () => openNote(n.id),
      mod: () => openNote(n.id, { newTab: true }),
      alt: () => openNote(n.id, { split: "row" }),
    }));
});
const noteActions = computed<Entry[]>(() => {
  const note = activeNote();
  const leafHooks = tabs.hooks.get(tabs.active.activeLeaf);
  return [
    action("newNote", t("notes.shell.tree.newNote"), () => newNote(), "newNote", Plus),
    action("newCanvas", t("notes.shell.tree.newCanvas"), () => newCanvas(), undefined, Plus),
    action("newBase", t("notes.shell.tree.newBase"), () => newBase(), undefined, Plus),
    action("newNoteFolder", `${t("notes.shell.title")}: ${t("notes.shell.tree.newFolder")}`, () => newFolder(), undefined, Plus),
    action("newNotebook", t("notes.shell.notebook.new"), newNotebook, undefined, Plus),
    action("quickNote", t("actions.quickNote"), () => ui.togglePalette("notes"), "quickNote"),
    action("dailyNote", t("actions.dailyNote"), () => openDaily(), "dailyNote"),
    action("uniqueNote", t("notes.shell.tree.unique"), uniqueNote),
    action("randomNote", t("notes.shell.tree.random"), randomNote),
    action("noteGraph", t("actions.noteGraph"), () => openGraph(), "noteGraph"),
    action("searchNotes", t("actions.searchNotes"), () => searchNotes(), "searchNotes"),
    ...(note
      ? [
          action("localGraph", t("notes.shell.tree.localGraph"), () => openGraph(note.id)),
          action("noteHistory", t("notes.shell.history.title"), () => ui.open("noteHistory", { noteId: note.id })),
          action("toggleInspector", t("actions.toggleInspector"), () => leafHooks?.inspect?.(), "toggleInspector"),
          ...(leafHooks?.toggleMode ? [action("toggleNoteMode", t("actions.toggleNoteMode"), leafHooks.toggleMode, "toggleNoteMode")] : []),
          ...(note.format === "markdown" ? [action("insertTemplate", t("notes.shell.insertTemplate"), insertTemplate)] : []),
        ]
      : []),
    ...(notes.current
      ? [
          action("notesExport", t("notes.shell.notebook.export"), () => notes.current && ui.open("notesExport", { notebookId: notes.current.id })),
          action("notebook", t("notes.shell.notebook.settings"), () => notes.current && ui.open("notebook", { value: notes.current })),
        ]
      : []),
  ];
});
/** The core searches the requests: their trees are not loaded here. */
const hits = ref<ApiSearchHit[]>([]);
const asking = ref(false);
let asked = 0;
watch(text, (query) => {
  const mine = ++asked;
  asking.value = !!query.trim() && !onlyNotes.value && api.collections.length > 0;
  if (!asking.value) return void (hits.value = []);
  setTimeout(() => {
    if (mine !== asked) return;
    // Without the requests the rest of the palette is still useful.
    apiSearch(query, 30)
      .then((found) => mine === asked && (hits.value = found), () => undefined)
      .finally(() => mine === asked && (asking.value = false));
  }, 90);
});
const requestEntries = computed<Entry[]>(() =>
  hits.value.map(({ collectionId, collection, folder, request: r }): Entry => ({
    id: `r:${collectionId}:${r.id}`,
    type: "request",
    icon: Braces,
    title: r.name || r.url,
    detail: `${methodLabel(r.method, r.kind)} ${[collection, folder].filter(Boolean).join(" / ")}`,
    search: `${r.name} ${r.url}`,
    also: `${r.method} ${collection} ${folder}`,
    env: api.envOf(collectionId),
    run: () => openRequest(collectionId, r.id),
    alt: () => openRequest(collectionId, r.id, "row"),
  })),
);
const apiEntries = computed<Entry[]>(() =>
  api.collections.map((c): Entry => ({
    id: `x:${c.id}`,
    type: "collection",
    icon: Braces,
    title: c.name,
    detail: [api.activeEnvironment(c.id)?.name, api.hostOf(c.id)?.name].filter(Boolean).join(" · "),
    search: c.name,
    env: api.envOf(c.id),
    run: () => openApi(c.id),
    alt: () => openApi(c.id, { split: "row" }),
  })),
);
const apiActions = computed<Entry[]>(() => {
  const pane = tabs.activeLeaf?.pane;
  const collectionId = pane?.kind === "api" ? pane.collectionId : null;
  return [
    action("newRequest", t("actions.newRequest"), () => newRequest(), "newRequest", Plus),
    action("newCollection", t("api.shell.collection.new"), () => newCollection(), undefined, Plus),
    ...(isAndroid ? [] : [action("openApiFolder", t("api.shell.link.open"), () => openLinkedFolder())]),
    action("environments", t("api.shell.environment.manage"), () => ui.open("apiEnvironments", { collectionId })),
    ...(collectionId ? [action("runCollection", t("api.shell.menu.run"), () => openRunner(collectionId))] : []),
    action("openApis", t("actions.openApis"), () => tabs.openSingleton("apis"), "openApis"),
  ];
});
const favorites = computed(() => entities.lists.serviceLink.filter((l) => l.favorite && entities.sourceById.has(l.sourceId)));
/** What the tool says comes first; without it, the environment of the source. */
const applicationEnv = (name: string, source: FoundResource["source"]) => (name ? environmentOf(name) : sourceEnv(source));
const entries = computed<Entry[]>(() => onlyNotes.value ? noteEntries.value : [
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
  ...remoteItems(entities.lists.remoteDesktop, entities.lists.terminalConnection).map((r): Entry => {
    const { value } = r;
    const host = value.hostId ? entities.hostById.get(value.hostId)?.name : undefined;
    return {
      id: `m:${r.id}`,
      type: r.kind,
      icon: remoteIcon(r),
      title: r.name,
      detail: dbAddress(remoteAddress(r), host),
      search: `${r.name} ${value.address} ${r.kind === "desktop" ? r.value.protocol : r.value.kind} ${value.tags.join(" ")}`,
      env: entities.envThrough(value),
      run: () => openRemote(r),
    };
  }),
  ...apiEntries.value,
  ...requestEntries.value,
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
  ...entities.lists.dashboard.map((d): Entry => ({
    id: `b:${d.id}`,
    type: "dashboard",
    icon: LayoutDashboard,
    title: d.name,
    detail: "",
    search: d.name,
    run: () => openDashboard(d.id),
  })),
  ...entities.lists.boardLink.map((l): Entry => ({
    id: `k:${l.id}`,
    type: "board",
    icon: SquareKanban,
    title: l.name,
    detail: entities.lists.boardAccount.find((a) => a.id === l.accountId)?.name ?? "",
    search: l.name,
    run: () => openBoard(l.id),
  })),
  ...favorites.value.map((l): Entry => {
    const source = { type: "source" as const, sourceId: l.sourceId };
    return {
      id: `l:${l.id}`,
      type: "application",
      icon: Activity,
      title: l.name,
      detail: [sourceName(source), l.environment].filter(Boolean).join(" · "),
      search: l.name,
      env: applicationEnv(l.environment, source),
      run: () => tabs.open({ kind: "service", source, service: l.service, name: l.name, environment: l.environment }),
    };
  }),
  ...(isAndroid ? [] : [action("localTerminal", t("actions.localTerminal"), () => openLocalTerminal(), "localTerminal")]),
  ...profileMenu().filter((m) => m.run).map((m) => action(`profile:${m.label}`, t("profile.openNamed", { name: m.label }), m.run!, undefined, SquareTerminal)),
  action("newProfile", t("profile.new"), () => ui.open("profile", { value: newProfile() }), undefined, Plus),
  action("reopenTab", t("actions.reopenTab"), tabs.reopen, "reopenTab"),
  action("syncInput", t("actions.syncInput"), toggleSyncInput, "syncInput"),
  action("newHost", t("host.new"), () => ui.open("host", { value: newHost() }), "newHost", Plus),
  action("newDb", t("db.new"), () => ui.open("database", { value: newDb() }), undefined, Plus),
  ...newRemoteItems().map((m) => action(`new:${m.label}`, m.label!, m.run!, undefined, Plus)),
  action("newGroup", t("group.new"), () => ui.open("group", { value: newGroup() }), undefined, Plus),
  action("newCredential", t("credential.new"), () => ui.open("credential", { value: newCredential() }), undefined, Plus),
  action("newProject", t("project.new"), () => ui.open("group", { value: newGroup("credential") }), undefined, Plus),
  action("newIdentity", t("identity.new"), () => ui.open("identity", { value: newIdentity() }), undefined, Plus),
  action("newForward", t("tunnel.new"), () => ui.open("forward", { value: newForward() }), undefined, Plus),
  action("newSnippet", t("snippet.new"), () => ui.open("snippet", { value: newSnippet() }), undefined, Plus),
  action("newDashboard", t("observe.dashboard.new"), () => ui.open("dashboardNew", {}), undefined, Plus),
  action("newExplore", t("observe.explore.search.newExplore"), () => openExplore(null, "logs"), undefined, ChartLine),
  // One action; typing the name of a program also finds it.
  { ...action("import", t("import.action"), () => ui.open("import", {}), undefined, FileInput), also: IMPORT_SOURCES.map((s) => t(`import.${s.id}.name`)).join(" ") },
  action("saveWorkspace", t("workspaces.saveCurrent"), async () => {
    const name = await ui.prompt({ title: t("workspaces.saveCurrent"), label: t("common.name") });
    if (name) await saveWorkspace(name);
  }),
  ...NAV_PAGES.filter((k) => pageAvailable(k) && k !== "deck" && k !== "apis" && k !== "settings").map((k) => action(k, t("actions.goTo", { name: t(`nav.${k}`) }), () => tabs.openSingleton(k))),
  ...apiActions.value,
  ...noteActions.value,
  action("settings", t("actions.openSettings"), () => tabs.openSingleton("settings"), "openSettings"),
  action("transfers", t("actions.toggleTransfers"), () => (ui.dockOpen = !ui.dockOpen), "toggleTransfers"),
  action("sidebar", t("actions.toggleSidebar"), ui.toggleSidebar, "toggleSidebar"),
  action("lock", t("actions.lock"), vault.lock, "lock"),
  // Last: there may be thousands.
  ...noteEntries.value,
]);
const rank = (e: Entry) => Math.max(score(text.value, e.search), e.also ? score(text.value, `${e.search} ${e.also}`) * 0.7 : 0);
/** Offered when no note has exactly this name. */
const creation = computed<Entry[]>(() => {
  const name = text.value.trim();
  if (!name || !onlyNotes.value || noteEntries.value.some((e) => e.title.toLowerCase() === name.toLowerCase())) return [];
  return [{ id: "create", type: "action", icon: FilePlus, title: t("notes.shell.palette.create", { name }), detail: "", search: "", run: () => createNamed(name) }];
});
const local = computed(() => {
  if (!text.value.trim()) return entries.value.slice(0, 60);
  const found = entries.value
    .map((e) => ({ e, s: rank(e) }))
    .filter((x) => x.s > 0)
    .sort((a, b) => b.s - a.s)
    .slice(0, 60)
    .map((x) => x.e);
  return [...found, ...creation.value];
});

// What exists in the sources comes later, below the rest.
const { result: found, searching, failed } = useSourceSearch(() => text.value, () => !onlyNotes.value && entities.lists.observeSource.length + entities.lists.host.length > 0);
const FOUND_ICONS = { application: Activity, dashboard: LayoutDashboard, container: Box, unit: Cog, resource: Cloud };
const remote = computed(() =>
  mergeFound(found.value?.found ?? [], text.value, favorites.value).map((r): Entry => {
    const { source, resource } = r;
    const logs = () => openExplore(source, "logs", { service: resource.id });
    const run = {
      application: () => tabs.open({ kind: "service", source, service: resource.id, name: resource.name, environment: resource.environment }),
      dashboard: () => openWeb(resource.url),
      container: logs,
      unit: logs,
      resource: () => (resource.url ? openWeb(resource.url) : logs()),
    }[resource.kind];
    return { id: foundKey(r), type: resource.kind, icon: FOUND_ICONS[resource.kind], title: resource.name, detail: [r.sourceName, resource.detail, resource.environment].filter(Boolean).join(" · "), search: "", env: applicationEnv(resource.environment, source), run };
  }),
);
const { found: foundCards, searching: searchingCards, failed: failedCards } = useCardSearch(() => text.value, () => !onlyNotes.value);
const cards = computed(() =>
  foundCards.value.map((c): Entry => ({
    id: `t:${cardKey(c)}`,
    type: "card",
    icon: SquareKanban,
    title: c.card.title,
    detail: [c.card.key, c.place, c.card.status.name].filter(Boolean).join(" · "),
    search: "",
    run: () => openFound(c).catch(ui.fail),
  })),
);
const failures = computed(() => (failedCards.value.length ? t("observe.explore.search.failed", { names: failedCards.value.join(", ") }) : failed.value ? t("observe.explore.search.unavailable") : found.value?.failures.length ? t("observe.explore.search.failed", { names: found.value.failures.map((f) => f.sourceName).join(", ") }) : ""));
/** Searching finds names; for the content there is Explore. */
const inLogs = computed<Entry[]>(() => {
  const wanted = text.value.trim();
  if (onlyNotes.value || wanted.length < MIN_TEXT) return [];
  return [{ id: "logs", type: "action", icon: Search, title: t("observe.explore.search.logs", { text: wanted }), detail: "", search: "", run: () => openExplore(null, "logs", { text: wanted }) }];
});
const results = computed(() => [...local.value, ...cards.value, ...remote.value, ...inLogs.value]);
/** Rows that start another part of the list. */
const cardsAt = computed(() => local.value.length);
const remoteAt = computed(() => cardsAt.value + cards.value.length);

/**
 * The selection is an entry, not a position: results that arrive later never change what Enter does. While nothing but the search
 * in the logs is there, nothing is selected, so that the first answer can be. The requests, which are local, come before the sources.
 */
const current = shallowRef<string | null>(null);
const index = computed(() => results.value.findIndex((e) => e.id === current.value));
function settle() {
  if (index.value >= 0) return;
  const first = results.value[0];
  const early = (asking.value && !local.value.length) || (first?.id === "logs" && (searching.value || searchingCards.value));
  current.value = first && !early ? first.id : null;
}
watch(text, () => {
  current.value = null;
  settle();
});
watch([results, searching, searchingCards, asking], settle, { immediate: true });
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
  if (e.key === "ArrowDown") current.value = results.value[(index.value + 1) % n]?.id ?? null;
  else if (e.key === "ArrowUp") current.value = results.value[(Math.max(0, index.value) - 1 + n) % n]?.id ?? null;
  else if (e.key === "Enter") pick(results.value[index.value], (isMac ? e.metaKey : e.ctrlKey) ? "mod" : e.altKey ? "alt" : "run");
  else return;
  e.preventDefault();
}
const placeholder = computed(() => t(onlyNotes.value ? "notes.shell.palette.placeholder" : "palette.placeholder"));
const selected = computed(() => results.value[index.value]);
</script>
<template>
  <DialogRoot :open="true" @update:open="(o) => !o && (ui.paletteOpen = false)">
    <DialogPortal>
      <DialogOverlay class="scrim appear" />
      <DialogContent class="fixed left-1/2 top-[12vh] z-50 flex max-h-[62vh] w-[620px] max-w-[94vw] -translate-x-1/2 flex-col overflow-hidden rounded-lg border border-line bg-raised shadow-pop">
        <DialogTitle class="sr-only">{{ t("actions.palette") }}</DialogTitle>
        <DialogDescription class="sr-only">{{ placeholder }}</DialogDescription>
        <input
          v-model="text"
          type="text"
          role="combobox"
          aria-expanded="true"
          aria-controls="palette-list"
          :aria-activedescendant="selected ? `p-${index}` : undefined"
          :aria-label="placeholder"
          :placeholder="placeholder"
          class="h-11 shrink-0 border-b border-line bg-transparent px-4 text-base outline-none"
          @keydown="onKey"
        />
        <ul id="palette-list" ref="list" role="listbox" class="min-h-0 flex-1 overflow-y-auto p-1.5" :aria-label="t('actions.palette')">
          <template v-for="(e, i) in results" :key="e.id">
          <li v-if="i === cardsAt && cards.length" role="presentation" class="px-2.5 pb-1 pt-2.5 text-2xs font-medium text-faint">{{ t("boards.search.section") }}</li>
          <li v-if="i === remoteAt && remote.length" role="presentation" class="px-2.5 pb-1 pt-2.5 text-2xs font-medium text-faint">{{ t("observe.explore.search.section") }}</li>
          <li
            :id="`p-${i}`"
            role="option"
            :aria-selected="i === index"
            class="flex h-8 items-center gap-2.5 rounded-md px-2.5"
            :class="i === index && 'bg-accent-soft'"
            @pointermove="current = e.id"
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
          </template>
          <li v-if="!local.length && !cards.length && !remote.length && !searching && !searchingCards && !asking" class="px-3 py-6 text-muted">{{ t("palette.nothing", { text }) }}</li>
        </ul>
        <p v-if="searching || searchingCards || failures" class="flex shrink-0 items-center gap-1.5 px-4 pb-1.5 text-xs text-faint" role="status">
          <template v-if="searching || searchingCards"><UiSpinner :size="11" />{{ t(searching ? "observe.explore.search.searching" : "boards.search.searching") }}</template>
          <span v-else class="truncate">{{ failures }}</span>
        </p>
        <footer v-if="selected?.type === 'host'" class="flex gap-4 border-t border-line px-4 py-1.5 text-xs text-muted">
          <span><span class="kbd">Enter</span> {{ t("deck.terminal") }}</span>
          <span><span class="kbd">{{ displayCombo("Mod+Enter") }}</span> {{ t("deck.files") }}</span>
          <span v-if="selected.alt"><span class="kbd">{{ displayCombo("Alt+Enter") }}</span> {{ t("deck.database") }}</span>
        </footer>
        <footer v-else-if="selected?.type === 'credential'" class="flex gap-4 border-t border-line px-4 py-1.5 text-xs text-muted">
          <span><span class="kbd">Enter</span> {{ selected.hint }}</span>
          <span v-if="selected.mod"><span class="kbd">{{ displayCombo("Mod+Enter") }}</span> {{ t("common.edit") }}</span>
        </footer>
        <footer v-else-if="selected?.type === 'request' || selected?.type === 'collection'" class="flex gap-4 border-t border-line px-4 py-1.5 text-xs text-muted">
          <span><span class="kbd">Enter</span> {{ t("notes.shell.tree.open") }}</span>
          <span><span class="kbd">{{ displayCombo("Alt+Enter") }}</span> {{ t("notes.shell.tree.openBeside") }}</span>
        </footer>
        <footer v-else-if="selected?.type === 'note'" class="flex gap-4 border-t border-line px-4 py-1.5 text-xs text-muted">
          <span><span class="kbd">Enter</span> {{ t("notes.shell.tree.open") }}</span>
          <span><span class="kbd">{{ displayCombo("Mod+Enter") }}</span> {{ t("notes.shell.tree.openTab") }}</span>
          <span><span class="kbd">{{ displayCombo("Alt+Enter") }}</span> {{ t("notes.shell.tree.openBeside") }}</span>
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

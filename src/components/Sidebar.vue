<script setup lang="ts">
import { ArrowDownAZ, Braces, ChevronRight, Database, FileInput, Folder, FolderGit2, FolderPlus, Plus, Search, Server, SquareTerminal, TriangleAlert, X } from "@lucide/vue";
import { computed, nextTick, ref } from "vue";
import { useI18n } from "vue-i18n";
import type { ApiCollection } from "@/ipc/bindings/ApiCollection";
import type { DbConnection } from "@/ipc/bindings/DbConnection";
import type { Group } from "@/ipc/bindings/Group";
import type { GroupScope } from "@/ipc/bindings/GroupScope";
import type { Host } from "@/ipc/bindings/Host";
import { databaseMenu, deleteGroup, hostMenu, newRemoteItems, openDatabase, openFiles, openHost, openRemote, openTerminal, remoteMenu } from "@/lib/actions";
import { collectionMenu, importApis, newCollection, openApi, openLinkedFolder } from "@/lib/api/collections/actions";
import { newDb, newGroup, newHost, tagColor } from "@/lib/defaults";
import { hostAddress, isSsh } from "@/lib/host";
import { dbTarget } from "@/lib/pane-info";
import { compact, isAndroid, isTouch } from "@/lib/platform";
import { remoteAddress, remoteIcon, type RemoteItem } from "@/lib/remote";
import { hasOrder, moveBy, moveTo, placeOver, sortByName, type Place } from "@/lib/sidebar-order";
import { vTip, type Tip } from "@/lib/tooltip";
import { buildForest, prune, scopedGroups, type GroupNode } from "@/lib/tree";
import { useApi } from "@/stores/api";
import { useConnections } from "@/stores/connections";
import { useEntities } from "@/stores/entities";
import { useFilter } from "@/stores/filter";
import { useUi } from "@/stores/ui";
import BrandIcon from "./BrandIcon.vue";
import EnvBadge from "./EnvBadge.vue";
import StateDot from "./StateDot.vue";
import IconButton from "./ui/IconButton.vue";
import type { MenuItem } from "./ui/types";
import UiContextMenu from "./ui/UiContextMenu.vue";
import UiMenu from "./ui/UiMenu.vue";

const entities = useEntities();
const api = useApi();
const filter = useFilter();
const connections = useConnections();
const ui = useUi();
const { t } = useI18n();

const readCollapsed = (): string[] => {
  try {
    const v: unknown = JSON.parse(localStorage.getItem("ui.collapsed") ?? "[]");
    return Array.isArray(v) ? v.map(String) : [];
  } catch {
    return [];
  }
};
const collapsed = ref(new Set(readCollapsed()));
const width = ref(Math.min(460, Math.max(190, Number(localStorage.getItem("ui.sidebarWidth")) || 244)));

type Row = { key: string; depth: number; parent: string | null } & (
  | { type: "section"; scope: GroupScope; label: string; open: boolean; count: number }
  | { type: "group"; group: Group; open: boolean }
  | { type: "host"; host: Host }
  | { type: "db"; db: DbConnection }
  | { type: "remote"; item: RemoteItem }
  | { type: "api"; collection: ApiCollection }
);

const isOpen = (key: string) => filter.active || !collapsed.value.has(key);
const rows = computed<Row[]>(() => {
  const out: Row[] = [];
  const section = <T extends { groupId: string | null }>(key: string, scope: GroupScope, label: string, items: T[], leaf: (item: T, depth: number, parent: string) => Row) => {
    const open = isOpen(key);
    out.push({ type: "section", scope, key, depth: 0, parent: null, label, open, count: items.length });
    if (!open) return;
    const forest = buildForest(scopedGroups(entities.lists.group, scope), items);
    const walk = (nodes: GroupNode<T>[], parent: string) => {
      for (const n of nodes) {
        const at = `g:${n.group.id}`;
        const expanded = isOpen(at);
        out.push({ type: "group", key: at, depth: n.depth + 1, parent, group: n.group, open: expanded });
        if (!expanded) continue;
        walk(n.children, at);
        for (const item of n.items) out.push(leaf(item, n.depth + 2, at));
      }
    };
    walk(filter.active ? prune(forest.roots) : forest.roots, key);
    for (const item of forest.loose) out.push(leaf(item, 1, key));
  };
  section("s:hosts", "host", t("sidebar.hosts"), filter.hosts, (host, depth, parent) => ({ type: "host", key: `h:${host.id}`, depth, parent, host }));
  section("s:db", "database", t("sidebar.databases"), filter.databases, (db, depth, parent) => ({ type: "db", key: `d:${db.id}`, depth, parent, db }));
  section("s:remote", "remote", t("remote.title"), filter.remotes, (item, depth, parent) => ({ type: "remote", key: `r:${item.id}`, depth, parent, item }));
  section("s:api", "api", t("sidebar.apis"), filter.collections, (collection, depth, parent) => ({ type: "api", key: `a:${collection.id}`, depth, parent, collection }));
  return out;
});
const isLeaf = (row: Row) => row.type === "host" || row.type === "db" || row.type === "remote" || row.type === "api";

const focused = ref("s:hosts");
const tabStop = computed(() => (rows.value.some((r) => r.key === focused.value) ? focused.value : rows.value[0]?.key));
const tree = ref<HTMLElement | null>(null);

function toggle(key: string, open?: boolean) {
  const next = new Set(collapsed.value);
  if (open ?? next.has(key)) next.delete(key);
  else next.add(key);
  collapsed.value = next;
  localStorage.setItem("ui.collapsed", JSON.stringify([...next]));
}
async function focusRow(key: string | undefined) {
  if (!key) return;
  focused.value = key;
  await nextTick();
  tree.value?.querySelector<HTMLElement>(`[data-key="${CSS.escape(key)}"]`)?.focus();
}
/** With a finger, one tap opens. */
function onClick(row: Row) {
  if (!isLeaf(row)) return toggle(row.key);
  focused.value = row.key;
  if (isAndroid) activate(row);
}
function activate(row: Row) {
  if (row.type === "host") openHost(row.host);
  else if (row.type === "db") openDatabase(row.db.id);
  else if (row.type === "remote") openRemote(row.item);
  else if (row.type === "api") openApi(row.collection.id);
  else toggle(row.key);
}
function onKey(e: KeyboardEvent, row: Row) {
  if (e.target !== e.currentTarget) return;
  const list = rows.value;
  const at = list.findIndex((r) => r.key === row.key);
  const branch = row.type === "section" || row.type === "group";
  const actions: Record<string, () => void> = {
    ArrowDown: () => void focusRow(list[at + 1]?.key),
    ArrowUp: () => void focusRow(list[at - 1]?.key),
    Home: () => void focusRow(list[0]?.key),
    End: () => void focusRow(list.at(-1)?.key),
    ArrowRight: () => {
      if (branch && !row.open) toggle(row.key, true);
      else if (branch) void focusRow(list[at + 1]?.key);
    },
    ArrowLeft: () => {
      if (branch && row.open) toggle(row.key, false);
      else void focusRow(row.parent ?? undefined);
    },
    Enter: () => activate(row),
    " ": () => activate(row),
  };
  if (e.altKey && !e.ctrlKey && !e.metaKey && (e.key === "ArrowUp" || e.key === "ArrowDown")) {
    e.preventDefault();
    return void step(row, e.key === "ArrowUp" ? -1 : 1);
  }
  const action = actions[e.key];
  if (!action || e.ctrlKey || e.metaKey || e.altKey) return;
  e.preventDefault();
  action();
}
function menuFor(row: Row): MenuItem[] {
  const own = ownMenu(row);
  const sort = sortItem(row);
  return sort.length ? [...own, { separator: true }, ...sort] : own;
}
function ownMenu(row: Row): MenuItem[] {
  if (row.type === "host") return hostMenu(row.host);
  if (row.type === "db") return databaseMenu(row.db);
  if (row.type === "remote") return remoteMenu(row.item);
  if (row.type === "api") return collectionMenu(row.collection);
  if (row.type === "group") {
    const { group } = row;
    return [
      ...(group.scope === "database"
        ? [{ label: t("group.newDb"), icon: Database, run: () => ui.open("database", { value: { ...newDb(), groupId: group.id } }) }]
        : group.scope === "api"
          ? [{ label: t("group.newCollection"), icon: Braces, run: () => newCollection(group.id) }]
          : group.scope === "remote"
            ? newRemoteItems(group.id)
            : [{ label: t("group.newHost"), icon: Server, run: () => ui.open("host", { value: { ...newHost(), groupId: group.id } }) }]),
      { label: t("group.newSub"), icon: FolderPlus, run: () => ui.open("group", { value: newGroup(group.scope, group.id) }) },
      { separator: true },
      { label: t("common.edit"), run: () => ui.open("group", { value: group }) },
      { label: t("common.delete"), danger: true, run: () => void deleteGroup(group) },
    ];
  }
  if (row.scope === "database")
    return [
      { label: t("db.new"), icon: Database, run: () => ui.open("database", { value: newDb() }) },
      { label: t("group.new"), icon: FolderPlus, run: () => ui.open("group", { value: newGroup("database") }) },
      { separator: true },
      { label: t("import.action"), icon: FileInput, run: () => ui.open("import", { areas: ["databases"] }) },
    ];
  if (row.scope === "remote") return [...newRemoteItems(), { label: t("group.new"), icon: FolderPlus, run: () => ui.open("group", { value: newGroup("remote") }) }];
  if (row.scope === "api")
    return [
      { label: t("api.shell.collection.new"), icon: Braces, run: () => newCollection() },
      { label: t("group.new"), icon: FolderPlus, run: () => ui.open("group", { value: newGroup("api") }) },
      { separator: true },
      { label: t("import.action"), icon: FileInput, run: () => importApis() },
      ...(isAndroid ? [] : [{ label: t("api.shell.link.open"), icon: FolderGit2, run: () => void openLinkedFolder() }]),
    ];
  return [
    { label: t("host.new"), icon: Server, run: () => ui.open("host", { value: newHost() }) },
    { label: t("group.new"), icon: FolderPlus, run: () => ui.open("group", { value: newGroup() }) },
    { separator: true },
    { label: t("import.action"), icon: FileInput, run: () => ui.open("import", { areas: ["hosts"] }) },
  ];
}
const addItems = computed<MenuItem[]>(() => [
  { label: t("host.new"), icon: Server, run: () => ui.open("host", { value: newHost() }) },
  { label: t("db.new"), icon: Database, run: () => ui.open("database", { value: newDb() }) },
  ...newRemoteItems(),
  { label: t("api.shell.collection.new"), icon: Braces, run: () => newCollection() },
  { label: t("group.new"), icon: FolderPlus, run: () => ui.open("group", { value: newGroup() }) },
  { separator: true },
  { label: t("import.action"), icon: FileInput, run: () => ui.open("import", { areas: ["hosts", "databases", "apis"] }) },
]);

const RANK = { section: "", group: "", host: "host", db: "database", remote: "remote", api: "api" } as const;
/** What the row is for the order. `id` is `null` in a section. */
function subject(row: Row): { id: string | null; scope: GroupScope; group: boolean; parentId: string | null } {
  const parentId = row.parent?.startsWith("g:") ? row.parent.slice(2) : null;
  if (row.type === "section") return { id: null, scope: row.scope, group: true, parentId: null };
  if (row.type === "group") return { id: row.group.id, scope: row.group.scope, group: true, parentId };
  return { id: row.key.slice(2), scope: RANK[row.type], group: false, parentId };
}
function sortItem(row: Row): MenuItem[] {
  const { id, scope, group } = subject(row);
  return group && hasOrder(scope, id) ? [{ label: t("sidebar.sortByName"), icon: ArrowDownAZ, run: () => void sortByName(scope, id) }] : [];
}
/** The focus follows the row to its new place. */
async function step(row: Row, by: 1 | -1) {
  const { id, scope, group, parentId } = subject(row);
  if (!id || filter.active) return;
  await moveBy({ id, scope, group }, parentId, by);
  await focusRow(row.key);
}

/** Row being dragged and where it would go. Pointer events: WebView2 blocks the native drag. */
const dragged = ref<{ key: string; label: string; x: number; y: number } | null>(null);
const target = ref<{ key: string; place: Place } | null>(null);
const labelOf = (row: Row) => (row.type === "group" ? row.group.name : row.type === "host" ? row.host.name : row.type === "db" ? row.db.name : row.type === "remote" ? row.item.name : row.type === "api" ? row.collection.name : row.label);
const EDGE = 24;
function startDrag(e: PointerEvent, row: Row) {
  const { id, scope, group } = subject(row);
  if (!id || e.button !== 0 || isTouch(e) || (e.target instanceof Element && e.target.closest("button"))) return;
  const moving = { id, scope, group };
  const { clientX: x0, clientY: y0 } = e;
  let at = { x: x0, y: y0 };
  let frame = 0;
  let timer: ReturnType<typeof setTimeout> | undefined;
  let lingering: string | null = null;
  const hover = () => {
    const el = document.elementFromPoint(at.x, at.y)?.closest<HTMLElement>("[data-key]");
    const over = el && tree.value?.contains(el) ? rows.value.find((r) => r.key === el.dataset.key) : undefined;
    const box = el?.getBoundingClientRect();
    const place = over && box ? placeOver(moving, { ...subject(over), at: (at.y - box.top) / box.height }, entities.lists.group) : null;
    target.value = over && place ? { key: over.key, place } : null;
    // Stopping over a closed group opens it.
    const closed = place?.where === "into" && over && "open" in over && !over.open ? over.key : null;
    if (closed === lingering) return;
    lingering = closed;
    clearTimeout(timer);
    if (closed) timer = setTimeout(() => toggle(closed, true), 700);
  };
  const scroll = () => {
    const box = tree.value?.getBoundingClientRect();
    const by = !box || at.x < box.left || at.x > box.right ? 0 : at.y < box.top + EDGE ? -7 : at.y > box.bottom - EDGE ? 7 : 0;
    if (by) {
      tree.value!.scrollTop += by;
      hover();
    }
    frame = requestAnimationFrame(scroll);
  };
  const move = (m: PointerEvent) => {
    at = { x: m.clientX, y: m.clientY };
    if (!dragged.value) {
      if (Math.hypot(at.x - x0, at.y - y0) < 6) return;
      frame = requestAnimationFrame(scroll);
    }
    dragged.value = { key: row.key, label: labelOf(row), ...at };
    hover();
  };
  const up = () => {
    const place = target.value?.place;
    const active = !!dragged.value;
    end();
    if (!active) return;
    // The click that ends the drag must not open or close the group under the pointer.
    addEventListener("click", swallow, { capture: true, once: true });
    setTimeout(() => removeEventListener("click", swallow, { capture: true }), 0);
    if (place) void moveTo(moving, place);
  };
  const key = (k: KeyboardEvent) => {
    if (k.key !== "Escape" || !dragged.value) return;
    k.stopPropagation();
    end();
  };
  function end() {
    clearTimeout(timer);
    cancelAnimationFrame(frame);
    dragged.value = target.value = null;
    removeEventListener("pointermove", move);
    removeEventListener("pointerup", up);
    removeEventListener("pointercancel", end);
    removeEventListener("keydown", key, { capture: true });
  }
  addEventListener("pointermove", move);
  addEventListener("pointerup", up);
  addEventListener("pointercancel", end);
  addEventListener("keydown", key, { capture: true });
}
const swallow = (e: Event) => {
  e.stopPropagation();
  e.preventDefault();
};
const isTarget = (row: Row, where: Place["where"]) => target.value?.key === row.key && target.value.place.where === where;

/** At the side of the bar, not to cover the rows below. */
function tipOf(row: Row): Tip | null {
  const tip = (text: string, detail?: string | null): Tip => ({ text, detail: detail || undefined, side: "right" });
  if (row.type === "host") return tip(row.host.name, hostAddress(row.host, entities.userOf(row.host)));
  if (row.type === "db") return tip(row.db.name, dbTarget(row.db));
  if (row.type === "remote") return tip(row.item.name, remoteAddress(row.item));
  if (row.type === "api") return tip(row.collection.name, row.collection.link?.path);
  return row.type === "group" ? tip(row.group.name) : null;
}

function setWidth(px: number) {
  width.value = Math.min(460, Math.max(190, px));
  localStorage.setItem("ui.sidebarWidth", String(width.value));
}
function startResize(e: PointerEvent) {
  const el = e.currentTarget as HTMLElement;
  el.setPointerCapture(e.pointerId);
  const from = e.clientX - width.value;
  const move = (m: PointerEvent) => setWidth(m.clientX - from);
  el.addEventListener("pointermove", move);
  el.addEventListener("lostpointercapture", () => el.removeEventListener("pointermove", move), { once: true });
}
</script>
<template>
  <aside class="relative flex min-h-0 flex-col border-r border-line bg-panel" :style="{ width: compact ? 'auto' : `${width}px` }" :aria-label="$t('sidebar.label')">
    <div class="flex items-center gap-1 p-2">
      <div class="relative flex-1">
        <Search :size="13" class="pointer-events-none absolute left-2 top-[7.5px] text-faint" aria-hidden="true" />
        <input id="sidebar-search" v-model="filter.text" type="text" class="field pl-7" :placeholder="$t('sidebar.search')" :aria-label="$t('sidebar.search')" @keydown.esc="filter.text = ''" @keydown.down.prevent="focusRow(rows[0]?.key)" />
        <button v-if="filter.text" type="button" class="icon-btn absolute right-0.5 top-px" :aria-label="$t('common.clear')" @click="filter.text = ''"><X :size="13" aria-hidden="true" /></button>
      </div>
      <UiMenu :items="addItems" align="end">
        <button v-tip="$t('common.add')" type="button" class="icon-btn" :aria-label="$t('common.add')"><Plus :size="16" aria-hidden="true" /></button>
      </UiMenu>
    </div>
    <div ref="tree" role="tree" class="min-h-0 flex-1 overflow-y-auto px-1.5 pb-3" :aria-label="$t('sidebar.label')">
      <UiContextMenu v-for="row in rows" :key="row.key" :items="menuFor(row)">
        <div
          v-tip="tipOf(row)"
          role="treeitem"
          :data-key="row.key"
          :aria-level="row.depth + 1"
          :aria-expanded="'open' in row ? row.open : undefined"
          :tabindex="row.key === tabStop ? 0 : -1"
          data-keep-keys="Alt+Up Alt+Down"
          class="group relative flex h-[26px] items-center gap-1.5 touch:h-10 rounded-sm pr-1 hover:bg-hover focus-visible:-outline-offset-2"
          :class="[row.type === 'section' && 'mt-2 text-xs font-semibold text-muted first:mt-0', isTarget(row, 'into') && 'bg-accent-soft', row.key === dragged?.key && 'opacity-50']"
          :style="{ paddingLeft: `${4 + Math.max(0, row.depth - 1) * 12 + (isLeaf(row) ? 6 : 0)}px` }"
          @click="onClick(row)"
          @pointerdown="startDrag($event, row)"
          @dblclick="!isAndroid && isLeaf(row) && activate(row)"
          @focus="focused = row.key"
          @keydown="onKey($event, row)"
        >
          <span v-if="isTarget(row, 'before') || isTarget(row, 'after')" class="pointer-events-none absolute right-0 h-0.5 rounded-full bg-accent" :class="isTarget(row, 'before') ? '-top-px' : '-bottom-px'" :style="{ left: `${4 + Math.max(0, row.depth - 1) * 12}px` }" aria-hidden="true" />
          <template v-if="row.type === 'section' || row.type === 'group'">
            <ChevronRight :size="13" class="shrink-0 text-faint transition-transform" :class="row.open && 'rotate-90'" aria-hidden="true" />
            <template v-if="row.type === 'group'">
              <Folder :size="14" class="shrink-0" :style="{ color: tagColor(row.group.color) ?? 'var(--faint)' }" aria-hidden="true" />
              <span class="truncate">{{ row.group.name }}</span>
            </template>
            <template v-else><span class="flex-1">{{ row.label }}</span><span class="pr-1 font-normal tabular-nums text-faint">{{ row.count }}</span></template>
          </template>
          <template v-else-if="row.type === 'host'">
            <StateDot :state="connections.stateOf(row.host.id)" />
            <BrandIcon :os="row.host.os" />
            <span class="min-w-0 flex-1 truncate">{{ row.host.name }}</span>
            <span class="hidden shrink-0 group-hover:flex group-focus-within:flex">
              <IconButton v-if="isSsh(row.host)" class="size-[22px]!" tabindex="-1" :icon="SquareTerminal" :size="13" :label="$t('host.terminal')" @click.stop="openTerminal(row.host.id)" />
              <IconButton class="size-[22px]!" tabindex="-1" :icon="Folder" :size="13" :label="$t('host.files')" @click.stop="openFiles(row.host.id)" />
            </span>
            <EnvBadge :env="row.host.environment" />
          </template>
          <template v-else-if="row.type === 'remote'">
            <component :is="remoteIcon(row.item)" :size="14" :stroke-width="1.75" class="mx-0.5 shrink-0 text-muted" aria-hidden="true" />
            <span class="min-w-0 truncate">{{ row.item.name }}</span>
            <span v-if="tagColor(row.item.value.color)" class="size-2 shrink-0 rounded-[2px]" :style="{ background: tagColor(row.item.value.color)! }" />
            <span class="flex-1" />
            <EnvBadge :env="entities.envThrough(row.item.value)" />
          </template>
          <template v-else-if="row.type === 'api'">
            <Braces :size="14" :stroke-width="1.75" class="mx-px shrink-0" :style="{ color: tagColor(row.collection.color) ?? 'var(--faint)' }" aria-hidden="true" />
            <span class="min-w-0 flex-1 truncate">{{ row.collection.name }}</span>
            <TriangleAlert v-if="row.collection.link?.error" :size="13" class="shrink-0 text-danger" :aria-label="$t('api.shell.link.missing')" />
            <FolderGit2 v-else-if="row.collection.link" :size="13" class="shrink-0 text-faint" :aria-label="$t('api.shell.link.linked')" />
            <EnvBadge :env="api.envOf(row.collection.id)" />
          </template>
          <template v-else>
            <BrandIcon :driver="row.db.driver" />
            <span class="min-w-0 truncate">{{ row.db.name }}</span>
            <span v-if="tagColor(row.db.color)" class="size-2 shrink-0 rounded-[2px]" :style="{ background: tagColor(row.db.color)! }" />
            <span class="flex-1" />
            <EnvBadge :env="entities.dbEnv(row.db.id)" />
          </template>
        </div>
      </UiContextMenu>
      <p v-if="filter.active && !filter.hosts.length && !filter.databases.length && !filter.remotes.length && !filter.collections.length" class="px-3 py-4 text-muted">{{ $t("sidebar.nothing") }}</p>
    </div>
    <div
      v-if="!compact"
      role="separator"
      tabindex="0"
      aria-orientation="vertical"
      :aria-label="$t('sidebar.resize')"
      :aria-valuenow="width"
      aria-valuemin="190"
      aria-valuemax="460"
      class="absolute inset-y-0 -right-[3px] z-10 w-[6px] cursor-col-resize hover:bg-accent/40 focus-visible:bg-accent/40"
      @pointerdown.prevent="startResize"
      @keydown.left.prevent="setWidth(width - 12)"
      @keydown.right.prevent="setWidth(width + 12)"
    />
    <Teleport to="body"><div v-if="dragged" class="pointer-events-none fixed z-[70] max-w-60 truncate rounded-md border border-line bg-raised px-2 py-1 text-xs shadow-pop" :style="{ left: `${dragged.x + 12}px`, top: `${dragged.y + 10}px` }">{{ dragged.label }}</div></Teleport>
  </aside>
</template>

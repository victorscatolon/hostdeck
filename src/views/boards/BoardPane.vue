<script setup lang="ts">
import { openUrl } from "@tauri-apps/plugin-opener";
import { ArrowRight, CalendarRange, Copy, EllipsisVertical, ExternalLink, Flag, Link, PanelRightOpen, Plus, RefreshCw, SquareKanban, Star } from "@lucide/vue";
import { computed, nextTick, onBeforeUnmount, ref, shallowRef, toRef, useTemplateRef, watch } from "vue";
import { useI18n } from "vue-i18n";
import CardPanel from "@/components/boards/CardPanel.vue";
import CardTile from "@/components/boards/CardTile.vue";
import IconButton from "@/components/ui/IconButton.vue";
import type { MenuItem } from "@/components/ui/types";
import UiContextMenu from "@/components/ui/UiContextMenu.vue";
import UiEmpty from "@/components/ui/UiEmpty.vue";
import UiError from "@/components/ui/UiError.vue";
import UiMenu from "@/components/ui/UiMenu.vue";
import UiSearch from "@/components/ui/UiSearch.vue";
import UiSelect from "@/components/ui/UiSelect.vue";
import UiSpinner from "@/components/ui/UiSpinner.vue";
import type { BoardColumn } from "@/ipc/bindings/BoardColumn";
import type { CardScope } from "@/ipc/bindings/CardScope";
import type { CardSummary } from "@/ipc/bindings/CardSummary";
import { byColumn, byLane, destinations, isFiltering, laneOf, matches, ME, neighbours, noFilter, NOBODY, type LaneGroup } from "@/lib/boards/cards";
import { useCardDrag } from "@/lib/boards/drag";
import { targetOf, useBoard } from "@/lib/boards/use-board";
import { copyText } from "@/lib/clipboard";
import { formatDate } from "@/lib/format";
import type { PaneSpec } from "@/lib/layout";
import { useBoards } from "@/stores/boards";
import { useEntities } from "@/stores/entities";
import { useTabs } from "@/stores/tabs";
import { useUi } from "@/stores/ui";

const props = defineProps<{ leafId: string; pane: Extract<PaneSpec, { kind: "board" }>; visible: boolean; active: boolean }>();
const { t } = useI18n();
const entities = useEntities();
const store = useBoards();
const ui = useUi();
const link = computed(() => entities.lists.boardLink.find((l) => l.id === props.pane.linkId));
const account = computed(() => entities.lists.boardAccount.find((a) => a.id === link.value?.accountId));
const ctx = useBoard(link, toRef(props, "visible"));
void store.loadCapabilities().catch(ui.fail);
const can = computed(() => store.can(account.value?.tool));

// Filters
const filter = ref(noFilter());
const me = shallowRef<string | null>(null);
watch(
  () => link.value?.accountId,
  async (id) => {
    me.value = null;
    if (id) me.value = (await store.whoAmI(id).catch(() => null))?.id ?? null;
  },
  { immediate: true },
);
const shown = computed(() => (isFiltering(filter.value) ? ctx.cards.filter((c) => matches(c, filter.value, me.value)) : ctx.cards));
const distinct = (items: { id: string; name: string }[]) => [...new Map(items.map((i) => [i.id, i])).values()].sort((a, b) => a.name.localeCompare(b.name)).map((i) => ({ value: i.id, label: i.name }));
const people = computed(() => [
  { value: "", label: t("boards.board.everyone") },
  ...(me.value ? [{ value: ME, label: t("boards.board.me") }] : []),
  { value: NOBODY, label: t("boards.board.nobody") },
  ...distinct(ctx.cards.flatMap((c) => c.assignees)),
]);
const labels = computed(() => [{ value: "", label: t("boards.board.anyLabel") }, ...distinct(ctx.cards.flatMap((c) => c.labels).map((l) => ({ id: l.id, name: l.name || l.color || l.id })))]);

const types = computed(() => [{ value: "", label: t("boards.board.anyType") }, ...distinct(ctx.cards.flatMap((c) => c.cardType ?? []))]);

// Scope
const scopeKey = computed(() => (ctx.scope.type === "sprint" ? ctx.scope.sprintId : ctx.scope.type === "board" ? "" : "\u0001backlog"));
const scopes = computed(() => {
  const sprints = ctx.board?.sprints ?? [];
  return [
    { value: "", label: t(ctx.board?.activeOnly && sprints.some((s) => s.state === "active") ? "boards.board.currentSprint" : "boards.board.current") },
    ...sprints.map((s) => ({ value: s.id, label: s.state === "future" ? t("boards.board.future", { name: s.name }) : s.name })),
    { value: "\u0001backlog", label: t("boards.board.backlog") },
  ];
});
function chooseScope(value: string) {
  const next: CardScope = value === "" ? { type: "board" } : value === "\u0001backlog" ? { type: "backlog" } : { type: "sprint", sprintId: value };
  void ctx.show(next);
}

// Columns
const OUTSIDE = "";
const lanes = computed(() => ctx.board?.lanes ?? []);
const laneName = (name: string) => name || t("boards.board.defaultLane");
const groups = computed(() => byColumn(shown.value, ctx.board?.columns ?? []));
const totals = computed(() => byColumn(ctx.cards, ctx.board?.columns ?? []));
interface Column extends BoardColumn {
  /** In the order of the lanes, if there are any. */
  cards: CardSummary[];
  groups: LaneGroup[];
  total: number;
}
const columns = computed<Column[]>(() => {
  const all = (ctx.board?.columns ?? []).map((c) => {
    const lanesOf = byLane(groups.value.get(c.id) ?? [], lanes.value);
    return { ...c, cards: lanesOf.flatMap((l) => l.cards), groups: lanesOf, total: totals.value.get(c.id)?.length ?? 0 };
  });
  const outside = totals.value.get(OUTSIDE);
  const cards = groups.value.get(OUTSIDE) ?? [];
  return outside?.length ? [...all, { id: OUTSIDE, name: t("boards.board.outside"), statuses: [], min: null, max: null, cards, groups: byLane(cards, []), total: outside.length }] : all;
});
const accepts = (id: string) => !!ctx.board?.columns.find((c) => c.id === id)?.statuses.length;
const limitOf = (c: Column) => (c.max !== null && c.total > c.max ? t("boards.board.over", { n: c.max }) : c.min !== null && c.total < c.min ? t("boards.board.under", { n: c.min }) : "");

// Moving
const strip = useTemplateRef<HTMLElement>("strip");
const spoken = ref("");
const columnOf = (id: string) => columns.value.find((c) => c.cards.some((x) => x.id === id));
/** `laneId` is the lane it goes to; without one, it stays in the one it is. */
function drop(id: string, columnId: string, beforeId: string | null, laneId: string | null = null) {
  const from = columnOf(id);
  const target = columns.value.find((c) => c.id === columnId);
  const card = from?.cards.find((c) => c.id === id);
  if (!from || !target || !card) return;
  const now = laneOf(card, lanes.value);
  const lane = target.groups.find((g) => g.id === (laneId ?? now)) ?? target.groups[0];
  const others = lane.cards.filter((c) => c.id !== id);
  const canRank = !!ctx.board?.canRank;
  if (from.id === columnId && lane.id === now) {
    const next = lane.cards[lane.cards.findIndex((c) => c.id === id) + 1]?.id ?? null;
    if (!canRank || next === beforeId) return;
  }
  const at = beforeId ? others.findIndex((c) => c.id === beforeId) : others.length;
  spoken.value = t("boards.board.moved", { card: cardName(id), column: lane.id === null ? target.name : `${target.name}, ${laneName(lane.name)}`, n: at + 1 });
  return ctx.move(id, targetOf(columnId, { ...(canRank ? neighbours(others, beforeId) : {}), laneId: lane.id === now ? null : lane.id }));
}
const cardName = (id: string) => {
  const card = ctx.cards.find((c) => c.id === id);
  return card?.key || card?.title || "";
};
const { drag, start } = useCardDrag(() => strip.value, accepts, (id, column, before, lane) => void drop(id, column, before, lane));
function press(e: PointerEvent, card: CardSummary) {
  if (!ctx.busy.has(card.id)) start(e, card.id, card.title);
}
const marks = (c: Column) => drag.id !== null && drag.column === c.id;
const marksLane = (c: Column, g: LaneGroup) => marks(c) && drag.lane === g.id;

const focusCard = (id: string | undefined) => id !== undefined && strip.value?.querySelector<HTMLElement>(`[data-card="${CSS.escape(id)}"]`)?.focus();
async function key(e: KeyboardEvent, card: CardSummary) {
  const x = e.key === "ArrowLeft" ? -1 : e.key === "ArrowRight" ? 1 : 0;
  const y = e.key === "ArrowUp" ? -1 : e.key === "ArrowDown" ? 1 : 0;
  if ((!x && !y) || e.ctrlKey || e.metaKey || e.shiftKey) return;
  e.preventDefault();
  const at = columns.value.findIndex((c) => c.cards.some((k) => k.id === card.id));
  const { cards } = columns.value[at];
  const row = cards.findIndex((c) => c.id === card.id);
  if (!e.altKey) {
    if (y) return focusCard(cards[row + y]?.id);
    // Empty columns are skipped.
    for (let i = at + x; columns.value[i]; i += x) {
      const next = columns.value[i].cards;
      if (next.length) return focusCard(next[Math.min(row, next.length - 1)].id);
    }
    return;
  }
  if (ctx.busy.has(card.id)) return void (spoken.value = t("boards.board.waiting", { card: cardName(card.id) }));
  if (y) {
    const other = cards.at(row + y);
    if (row + y < 0 || !other) return;
    const lane = laneOf(other, lanes.value);
    // At the edge of a lane it goes to the next one that has cards.
    const crosses = lane !== laneOf(card, lanes.value);
    const next = crosses ? (y < 0 ? undefined : other) : y < 0 ? other : cards.slice(row + 2, row + 3).find((c) => laneOf(c, lanes.value) === lane);
    void drop(card.id, columns.value[at].id, next?.id ?? null, lane);
  } else {
    let i = at + x;
    while (columns.value[i] && !accepts(columns.value[i].id)) i += x;
    if (!columns.value[i]) return;
    const mine = (c: Column) => c.groups.find((g) => g.id === laneOf(card, lanes.value))?.cards ?? c.cards;
    void drop(card.id, columns.value[i].id, mine(columns.value[i]).at(mine(columns.value[at]).findIndex((c) => c.id === card.id))?.id ?? null);
  }
  await nextTick();
  focusCard(card.id);
}

// Card open beside the board
const openId = ref<string | null>(null);
/** Stays open when the refresh takes the card off the screen, as when it goes to another sprint. */
const opened = shallowRef<CardSummary | null>(null);
watch([openId, () => ctx.cards], () => (opened.value = openId.value === null ? null : (ctx.cards.find((c) => c.id === openId.value) ?? opened.value)), { flush: "sync" });
const panel = useTemplateRef<InstanceType<typeof CardPanel>>("panel");
const mayLeave = async () => !panel.value?.dirty() || (await ui.confirm({ title: t("boards.card.discard"), confirmLabel: t("boards.card.discardConfirm"), danger: true }));
async function openCard(id: string | null) {
  if (id === openId.value || !(await mayLeave())) return;
  const last = openId.value;
  openId.value = id;
  await nextTick();
  if (id === null) return void focusCard(last ?? undefined);
  // The panel takes part of the width: the card and its column stay in sight.
  strip.value?.querySelector(`[data-card="${CSS.escape(id)}"]`)?.scrollIntoView({ block: "nearest", inline: "nearest" });
}
const open = (url: string | null | undefined) => url && void openUrl(url).catch(ui.fail);
const copy = (text: string) => void copyText(text).then(() => ui.ok(t("boards.card.copied")), ui.fail);
const flagText = (c: CardSummary) => t(can.value.flag === "native" ? (c.flagged ? "boards.card.unflag" : "boards.card.flag") : c.flagged ? "boards.card.unflagLabel" : "boards.card.flagLabel");
const sprintsOf = (c: CardSummary): MenuItem[] => {
  const sprints = ctx.board?.sprints ?? [];
  if (!can.value.sprints || !sprints.length) return [];
  const to = (id: string | null, name: string): MenuItem => ({ label: t("boards.card.toSprint", { name }), icon: CalendarRange, disabled: ctx.busy.has(c.id), run: () => void ctx.edit(c, { type: "sprint", id }).catch(ui.fail) });
  return [{ separator: true }, ...sprints.filter((s) => s.id !== c.sprintId).map((s) => to(s.id, s.name)), ...(c.sprintId === null ? [] : [to(null, t("boards.board.backlog"))])];
};
const menuOf = (c: CardSummary): MenuItem[] => {
  const busy = ctx.busy.has(c.id);
  return [
    { label: t("boards.card.open"), icon: PanelRightOpen, run: () => void openCard(c.id) },
    { label: flagText(c), icon: Flag, disabled: busy, run: () => void ctx.edit(c, { type: "flag", on: !c.flagged }).catch(ui.fail) },
    { separator: true },
    ...destinations(ctx.board!, c).map((d) => ({ label: t("boards.card.moveTo", { name: d.status && d.status !== d.column ? `${d.column} · ${d.status}` : d.column }), icon: ArrowRight, disabled: busy, run: () => void ctx.move(c.id, targetOf(d.columnId, { statusId: d.statusId })) })),
    ...sprintsOf(c),
    { separator: true },
    ...(c.key ? [{ label: t("boards.card.copyKey", { key: c.key }), icon: Copy, run: () => copy(c.key) }] : []),
    ...(c.url ? [{ label: t("boards.card.copyLink"), icon: Link, run: () => copy(c.url!) }, { label: t("boards.board.open"), icon: ExternalLink, run: () => open(c.url) }] : []),
  ];
};

function newCard(columnId?: string) {
  const at = link.value;
  if (!at || !ctx.board) return;
  ui.open("boardCardNew", {
    link: at,
    board: ctx.board,
    columnId,
    sprintId: ctx.scope.type === "sprint" ? ctx.scope.sprintId : null,
    onCreated: ({ card, sprintError, stop }, request) => {
      if (sprintError) ui.toast("error", t("boards.newCard.sprintError", { card: card.key || card.title }), t(`errors.${sprintError.code}.action`), sprintError);
      else ui.ok(t("boards.newCard.created", { card: card.key || card.title }), card.status.name ? t("boards.newCard.createdIn", { column: card.status.name }) : undefined);
      if (!can.value.sprints || ctx.inScope(card.sprintId)) ctx.put(card);
      if (stop) ctx.goOn(card, request, stop);
    },
  });
}
/** N, with the focus on the board: the card starts in the column of the focus. */
function shortcut(e: KeyboardEvent) {
  if (e.key.toLowerCase() !== "n" || e.ctrlKey || e.metaKey || e.altKey || e.repeat) return;
  e.preventDefault();
  newCard((e.target as HTMLElement).closest<HTMLElement>("[data-column]")?.dataset.column || undefined);
}
const menu = computed<MenuItem[]>(() => [
  ...(ctx.board?.info.url ? [{ label: t("boards.board.open"), icon: ExternalLink, run: () => open(ctx.board!.info.url) }] : []),
  { label: t(link.value?.favorite ? "boards.page.unfavorite" : "boards.page.favorite", { name: link.value?.name ?? "" }), icon: Star, run: () => ctx.remember({ favorite: !link.value!.favorite }) },
  { label: t("boards.board.all"), icon: SquareKanban, run: () => useTabs().openSingleton("boards") },
]);

const search = useTemplateRef<InstanceType<typeof UiSearch>>("search");
const unregister = useTabs().register(props.leafId, { focus: () => strip.value?.focus({ preventScroll: true }), find: () => search.value?.focus(), canClose: mayLeave });
onBeforeUnmount(unregister);
</script>
<template>
  <div class="@container flex h-full flex-col">
    <UiEmpty v-if="!link && entities.loaded" :icon="SquareKanban" :title="t('boards.board.missing')" :body="t('boards.board.missingBody')"><button type="button" class="btn" @click="useTabs().openSingleton('boards')">{{ t("boards.board.all") }}</button></UiEmpty>
    <template v-else-if="link">
      <h1 class="sr-only">{{ link.name }}</h1>
      <div class="flex shrink-0 flex-wrap items-center gap-x-2 gap-y-1.5 border-b border-line px-3 py-1.5" role="toolbar" :aria-label="t('boards.board.tools')">
        <UiSearch ref="search" v-model="filter.text" class="max-w-60" :label="t('boards.board.search')" />
        <UiSelect v-if="can.sprints && ctx.board?.sprints.length" class="w-auto! min-w-32 max-w-56" :model-value="scopeKey" :options="scopes" :label="t('boards.board.scope')" @update:model-value="chooseScope" />
        <UiSelect v-model="filter.who" class="w-auto! min-w-28 max-w-48" :options="people" :label="t('boards.board.who')" />
        <UiSelect v-if="labels.length > 1" v-model="filter.label" class="w-auto! min-w-28 max-w-48" :options="labels" :label="t('boards.board.label')" />
        <UiSelect v-if="types.length > 2 || filter.type" v-model="filter.type" class="w-auto! min-w-28 max-w-48" :options="types" :label="t('boards.newCard.type')" />
        <IconButton :icon="Flag" :size="14" :aria-pressed="filter.flagged" :label="t('boards.board.flagged')" @click="filter.flagged = !filter.flagged" />
        <template v-if="isFiltering(filter)">
          <span role="status" class="text-xs tabular-nums text-muted">{{ t("boards.board.filtered", { shown: shown.length, total: ctx.cards.length }) }}</span>
          <button type="button" class="btn btn-quiet" @click="filter = noFilter()">{{ t("boards.board.clear") }}</button>
        </template>
        <div class="ml-auto flex items-center gap-1">
          <UiSpinner v-if="ctx.loading" :size="14" class="mr-1" />
          <IconButton :icon="RefreshCw" :size="14" :label="t('boards.board.refresh')" @click="ctx.refresh()" />
          <UiMenu :items="menu" align="end"><IconButton :icon="EllipsisVertical" :size="14" :label="t('boards.board.more')" /></UiMenu>
          <button type="button" class="btn btn-primary ml-1" :disabled="!columns.length" @click="newCard()"><Plus :size="14" aria-hidden="true" />{{ t("boards.board.newCard") }}</button>
        </div>
      </div>
      <div v-if="ctx.error && ctx.readAt !== null" role="status" class="flex shrink-0 flex-wrap items-center gap-x-3 gap-y-1 border-b border-line bg-danger-soft px-3 py-1.5 text-xs">
        <span class="font-medium">{{ t("boards.board.stale", { time: formatDate(ctx.readAt) }) }}</span><span class="text-muted">{{ t(`errors.${ctx.error.code}.action`) }}</span>
      </div>
      <p v-if="ctx.truncated" role="status" class="shrink-0 border-b border-line bg-panel px-3 py-1.5 text-xs text-muted">{{ t("boards.board.truncated", { n: ctx.cards.length }) }}</p>
      <div class="relative flex min-h-0 flex-1">
        <div v-if="ctx.error && ctx.readAt === null" class="min-w-0 flex-1 overflow-y-auto"><UiError :error="ctx.error" @retry="ctx.refresh()" /></div>
        <p v-else-if="ctx.readAt === null" role="status" class="flex flex-1 items-center justify-center gap-2 text-muted"><UiSpinner />{{ t("common.loading") }}</p>
        <UiEmpty v-else-if="!columns.length" fill class="flex-1" :icon="SquareKanban" :title="t('boards.board.noColumns')" :body="t('boards.board.noColumnsBody')" />
        <div v-else ref="strip" class="flex min-w-0 flex-1 gap-2 overflow-x-auto p-2 outline-none" tabindex="-1" @keydown="shortcut">
          <p class="sr-only">{{ t("boards.board.hint") }}</p>
          <section v-for="c in columns" :key="c.id" :data-column="c.id" class="flex w-[272px] shrink-0 flex-col rounded-md border bg-panel" :class="marks(c) ? 'border-accent' : 'border-line'" :aria-label="c.name">
            <header class="flex h-9 shrink-0 items-center gap-2 pl-3 pr-1">
              <h2 class="min-w-0 truncate font-semibold">{{ c.name }}</h2>
              <span class="shrink-0 text-xs tabular-nums" :class="limitOf(c) ? 'font-medium text-danger' : 'text-muted'"><span class="sr-only">{{ t("boards.board.count", { n: c.total }, c.total) }} {{ limitOf(c) }}</span><span aria-hidden="true" :title="limitOf(c) || undefined">{{ c.max === null ? c.total : `${c.total}/${c.max}` }}</span></span>
              <span class="flex-1" />
              <IconButton v-if="c.statuses.length" :icon="Plus" :size="14" :label="t('boards.board.newCardIn', { name: c.name })" @click="newCard(c.id)" />
            </header>
            <div data-scroll class="flex min-h-0 flex-1 flex-col overflow-y-auto px-1.5 pb-2">
              <section v-for="g in c.groups" :key="g.id ?? ''" :data-lane="g.id ?? undefined" :class="g.id === null ? 'flex-1' : 'pb-2'" :aria-label="g.id === null ? undefined : laneName(g.name)">
                <h3 v-if="g.id !== null" class="flex h-7 items-center gap-1.5 px-1.5 text-xs text-muted" :class="marksLane(c, g) && 'text-accent!'"><span class="min-w-0 truncate font-medium">{{ laneName(g.name) }}</span><span class="tabular-nums">{{ g.cards.length }}</span></h3>
                <ul class="flex flex-col gap-1.5">
                  <li v-for="card in g.cards" :key="card.id">
                    <div v-if="marksLane(c, g) && drag.before === card.id && ctx.board?.canRank" class="mb-1.5 h-0.5 rounded-full bg-accent" aria-hidden="true" />
                    <UiContextMenu :items="menuOf(card)">
                      <CardTile :card="card" :busy="ctx.busy.has(card.id)" :selected="openId === card.id" :dragged="drag.id === card.id" :show-status="c.statuses.length > 1 || c.id === ''" @pointerdown="press($event, card)" @click="openCard(card.id)" @keydown="key($event, card)" />
                    </UiContextMenu>
                  </li>
                  <li v-if="marksLane(c, g) && drag.before === null && ctx.board?.canRank" class="h-0.5 shrink-0 rounded-full bg-accent" aria-hidden="true" />
                  <li v-if="!g.cards.length" class="px-1.5 py-2 text-xs text-faint">{{ t(c.statuses.length || c.id === "" ? "boards.board.emptyColumn" : "boards.board.noStatus") }}</li>
                </ul>
              </section>
            </div>
          </section>
        </div>
        <aside v-if="opened" class="absolute inset-0 z-10 bg-bg @3xl:static @3xl:w-[420px] @3xl:shrink-0 @3xl:border-l @3xl:border-line" @keydown.esc="openCard(null)">
          <CardPanel :key="opened.id" ref="panel" :ctx="ctx" :summary="opened" :can="can" :fixed-labels="account?.tool === 'trello'" @close="openCard(null)" @open="openCard" />
        </aside>
      </div>
      <p class="sr-only" aria-live="polite">{{ spoken }}</p>
      <div v-if="drag.id !== null" class="pointer-events-none fixed z-50 max-w-60 truncate rounded-md border border-accent bg-raised px-2.5 py-1.5 shadow-pop" :style="{ left: `${drag.x + 12}px`, top: `${drag.y + 8}px` }" aria-hidden="true">{{ drag.title }}</div>
    </template>
  </div>
</template>

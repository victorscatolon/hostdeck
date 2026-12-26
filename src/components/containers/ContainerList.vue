<script setup lang="ts">
import { ChevronRight, Copy, Info, Play, RotateCw, ScrollText, Square, SquareTerminal, Trash2 } from "@lucide/vue";
import { computed, ref, shallowRef } from "vue";
import { useI18n } from "vue-i18n";
import IconButton from "@/components/ui/IconButton.vue";
import type { MenuItem } from "@/components/ui/types";
import UiContextMenu from "@/components/ui/UiContextMenu.vue";
import type { ContainerItem } from "@/ipc/bindings/ContainerItem";
import type { ContainerSource } from "@/ipc/bindings/ContainerSource";
import type { ContainerStats } from "@/ipc/bindings/ContainerStats";
import { copyText } from "@/lib/clipboard";
import { sourceKey } from "@/lib/containers/engine";
import { accepts, type ActionType, type ProjectGroup } from "@/lib/containers/list";
import { useContainers } from "@/stores/containers";
import ContainerRow from "./ContainerRow.vue";

const props = defineProps<{ source: ContainerSource; groups: ProjectGroup[]; stats: ReadonlyMap<string, ContainerStats>; selected: string | null; disabled: boolean }>();
const emit = defineEmits<{ open: [item: ContainerItem, tab: "logs" | "info"]; terminal: [item: ContainerItem]; act: [items: ContainerItem[], type: ActionType, project: string | null] }>();
const { t } = useI18n();
const store = useContainers();
const box = ref<HTMLElement | null>(null);
const ACTIONS = [["start", Play], ["stop", Square], ["restart", RotateCw]] as const;

const keyOf = (g: ProjectGroup) => `${sourceKey(props.source)} ${g.project ?? ""}`;
const isOpen = (g: ProjectGroup) => !store.collapsed.has(keyOf(g));
const toggle = (g: ProjectGroup) => store.collapsed.delete(keyOf(g)) || store.collapsed.add(keyOf(g));
/** Without any project there is nothing to tell apart. */
const titled = computed(() => props.groups.some((g) => g.project !== null));
const targets = (g: ProjectGroup, type: ActionType) => g.all.filter((c) => accepts(c, type) && !store.busy.has(c.id));

function menuOf(item: ContainerItem): MenuItem[] {
  const off = props.disabled || store.busy.has(item.id);
  const act = (type: ActionType, icon: MenuItem["icon"]): MenuItem => ({ label: t(`containers.action.${type}`), icon, danger: type === "remove", disabled: off || !accepts(item, type), run: () => emit("act", [item], type, null) });
  return [
    { label: t("containers.detail.logs"), icon: ScrollText, run: () => emit("open", item, "logs") },
    { label: t("containers.openTerminal"), icon: SquareTerminal, disabled: props.disabled || item.state !== "running", run: () => emit("terminal", item) },
    { label: t("containers.detail.info"), icon: Info, run: () => emit("open", item, "info") },
    { separator: true },
    ...ACTIONS.map(([type, icon]) => act(type, icon)),
    { separator: true },
    { label: t("containers.copyName"), icon: Copy, run: () => void copyText(item.name) },
    { label: t("containers.copyId"), icon: Copy, run: () => void copyText(item.id) },
    { separator: true },
    act("remove", Trash2),
  ];
}
/** One menu for the whole list: with hundreds of rows, one each would weigh. */
const pointed = shallowRef<string | null>(null);
const menu = computed(() => {
  const item = props.groups.flatMap((g) => g.items).find((c) => c.id === pointed.value);
  return item ? menuOf(item) : [];
});
function onMenu(e: MouseEvent) {
  pointed.value = (e.target as Element).closest<HTMLElement>("[data-container]")?.dataset.container ?? null;
  // Outside the rows there is nothing to show.
  if (!pointed.value) e.stopPropagation();
}
function onKey(e: KeyboardEvent) {
  if (!(e.target as HTMLElement).hasAttribute("data-row") || e.altKey || e.ctrlKey || e.metaKey) return;
  const rows = [...(box.value?.querySelectorAll<HTMLElement>("[data-row]") ?? [])];
  const at = rows.indexOf(e.target as HTMLElement);
  const to = { ArrowDown: at + 1, ArrowUp: at - 1, Home: 0, End: rows.length - 1 }[e.key];
  if (to === undefined) return;
  e.preventDefault();
  rows[to]?.focus();
}
/** Back to the row whose details were open, or to the list. */
defineExpose({
  focus: (id: string | null) => (box.value?.querySelector<HTMLElement>(id ? `[data-container="${CSS.escape(id)}"] [data-row]` : "[data-row]") ?? box.value?.querySelector<HTMLElement>("[data-row]"))?.focus(),
});
</script>
<template>
  <UiContextMenu :items="menu">
    <div ref="box" class="c-list h-full overflow-y-auto" @contextmenu.capture="onMenu" @keydown="onKey">
      <div class="c-row sticky top-0 z-10 h-7 border-b border-line bg-bg pl-4 pr-2 text-xs font-medium text-muted" aria-hidden="true">
        <span>{{ t("containers.column.name") }}</span>
        <span class="c-image">{{ t("containers.column.image") }}</span>
        <span class="c-state">{{ t("containers.column.state") }}</span>
        <span class="c-ports">{{ t("containers.column.ports") }}</span>
        <span class="c-stats text-right">{{ t("containers.column.cpu") }}</span>
        <span class="c-stats text-right">{{ t("containers.column.memory") }}</span>
        <span />
      </div>
      <section v-for="g in groups" :key="g.project ?? ''" :aria-label="g.project ? t('containers.project', { name: g.project }) : t('containers.loose')">
        <header v-if="titled" class="flex h-7 touch:h-11 items-center gap-1 border-b border-line bg-panel pl-2 pr-2">
          <button type="button" data-row class="flex h-full min-w-0 flex-1 items-center gap-1.5 text-left focus-visible:-outline-offset-2" :aria-expanded="isOpen(g)" @click="toggle(g)">
            <ChevronRight :size="13" class="shrink-0 text-faint transition-transform" :class="isOpen(g) && 'rotate-90'" aria-hidden="true" />
            <span class="truncate font-semibold">{{ g.project ?? t("containers.loose") }}</span>
            <span class="shrink-0 text-xs tabular-nums text-muted">{{ t("containers.counts", { n: g.all.filter((c) => c.state === "running").length, total: g.all.length }) }}</span>
          </button>
          <template v-if="g.project">
            <IconButton v-for="[type, icon] in ACTIONS" :key="type" class="size-6!" :icon="icon" :size="13" :label="t(`containers.named.${type}`, { name: g.project })" :disabled="disabled || !targets(g, type).length" @click="emit('act', targets(g, type), type, g.project)" />
          </template>
        </header>
        <ul v-if="!titled || isOpen(g)">
          <ContainerRow
            v-for="c in g.items"
            :key="c.id"
            :item="c"
            :place="source.place"
            :stats="stats"
            :busy="store.busy.get(c.id)"
            :selected="c.id === selected"
            :disabled="disabled"
            :menu="menuOf"
            @open="emit('open', c, 'logs')"
            @logs="emit('open', c, 'logs')"
            @terminal="emit('terminal', c)"
            @act="emit('act', [c], $event, null)"
          />
        </ul>
      </section>
    </div>
  </UiContextMenu>
</template>
<style>
/* Columns leave from the least to the most important as the pane narrows. The details have them all. */
.c-list {
  container-type: inline-size;
}
.c-row {
  display: grid;
  align-items: center;
  column-gap: 12px;
  grid-template-columns: minmax(0, 1fr) auto;
}
.c-row :is(.c-image, .c-state, .c-ports, .c-stats, .c-more, .c-alias),
.c-row.c-row > :is(.c-image, .c-state, .c-ports, .c-stats) {
  display: none;
}
@container (min-width: 420px) {
  .c-row {
    grid-template-columns: minmax(0, 1fr) 96px 120px;
  }
  .c-row .c-more {
    display: inline-grid;
  }
  .c-row.c-row > .c-state {
    display: block;
  }
  .c-row :is(.c-dot, .c-busy) {
    display: none;
  }
}
@container (min-width: 600px) {
  .c-row {
    grid-template-columns: minmax(0, 1fr) 96px 52px 72px 120px;
  }
  .c-row.c-row > .c-stats {
    display: block;
  }
}
@container (min-width: 760px) {
  .c-row {
    grid-template-columns: minmax(0, 1fr) 96px minmax(0, 0.9fr) 52px 72px 120px;
  }
  .c-row.c-row > .c-ports {
    display: flex;
  }
}
@container (min-width: 980px) {
  .c-row {
    grid-template-columns: minmax(0, 1.3fr) minmax(0, 1fr) 112px minmax(0, 0.9fr) 56px 76px 120px;
  }
  .c-row.c-row > .c-image,
  .c-row .c-alias {
    display: block;
  }
}
</style>

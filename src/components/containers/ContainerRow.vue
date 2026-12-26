<script setup lang="ts">
import { Ellipsis, Play, RotateCw, ScrollText, Square, SquareTerminal } from "@lucide/vue";
import { openUrl } from "@tauri-apps/plugin-opener";
import { computed } from "vue";
import { useI18n } from "vue-i18n";
import IconButton from "@/components/ui/IconButton.vue";
import type { MenuItem } from "@/components/ui/types";
import UiMenu from "@/components/ui/UiMenu.vue";
import UiSpinner from "@/components/ui/UiSpinner.vue";
import type { ContainerItem } from "@/ipc/bindings/ContainerItem";
import type { ContainerPlace } from "@/ipc/bindings/ContainerPlace";
import type { ContainerStats } from "@/ipc/bindings/ContainerStats";
import { accepts, isAlive, portViews, type ActionType } from "@/lib/containers/list";
import { useUi } from "@/stores/ui";
import StateMark from "./StateMark.vue";
import StatsCells from "./StatsCells.vue";

const props = defineProps<{ item: ContainerItem; place: ContainerPlace; stats: ReadonlyMap<string, ContainerStats>; busy: ActionType | undefined; selected: boolean; disabled: boolean; menu: (item: ContainerItem) => MenuItem[] }>();
const emit = defineEmits<{ open: []; logs: []; terminal: []; act: [type: ActionType] }>();
const { t } = useI18n();
const ui = useUi();
const alive = computed(() => isAlive(props.item));
const ports = computed(() => portViews(props.item.ports, props.place));
const name = computed(() => props.item.service ?? props.item.name);
const off = computed(() => props.disabled || !!props.busy);
</script>
<template>
  <li class="c-row group h-7 touch:h-11 border-b border-line pl-4 pr-2 hover:bg-hover" :class="selected && 'bg-accent-soft! '" :data-container="item.id" :aria-busy="!!busy">
    <button type="button" data-row class="flex h-full min-w-0 items-center gap-2 text-left focus-visible:-outline-offset-2" :aria-label="t('containers.detailsOf', { name: item.name })" :aria-expanded="selected" :title="item.name" @click="emit('open')">
      <StateMark class="c-dot" :item="item" compact />
      <span class="truncate font-medium">{{ name }}</span>
      <span v-if="item.service && item.service !== item.name" class="c-alias min-w-0 truncate text-xs text-faint">{{ item.name }}</span>
    </button>
    <span class="c-image truncate font-mono text-xs text-muted" :title="item.image">{{ item.image }}</span>
    <span class="c-state min-w-0 truncate">
      <span v-if="busy" class="flex items-center gap-2 text-muted" role="status"><UiSpinner :size="11" />{{ t(`containers.doing.${busy}`) }}</span>
      <StateMark v-else class="max-w-full" :item="item" />
    </span>
    <span class="c-ports flex min-w-0 items-center gap-2 overflow-hidden font-mono text-xs" :title="ports.map((p) => p.label).join('  ')">
      <template v-for="p in ports" :key="p.key">
        <button v-if="p.url && alive" type="button" class="shrink-0 rounded-sm text-accent hover:underline focus-visible:-outline-offset-2" :title="t('containers.openPort', { url: p.url })" :aria-label="t('containers.openPort', { url: p.url })" @click="openUrl(p.url).catch(ui.fail)">{{ p.label }}</button>
        <span v-else class="shrink-0" :class="p.published ? 'text-muted' : 'text-faint'">{{ p.label }}</span>
      </template>
    </span>
    <StatsCells :id="item.id" :stats="stats" />
    <span class="flex items-center justify-end">
      <UiSpinner v-if="busy" class="c-busy mx-1.5" :size="12" />
      <IconButton v-if="alive" class="size-6!" :icon="Square" :size="13" :label="t('containers.named.stop', { name: item.name })" :disabled="off || !accepts(item, 'stop')" @click="emit('act', 'stop')" />
      <IconButton v-else class="size-6!" :icon="Play" :size="13" :label="t('containers.named.start', { name: item.name })" :disabled="off || !accepts(item, 'start')" @click="emit('act', 'start')" />
      <IconButton class="c-more size-6!" :icon="RotateCw" :size="13" :label="t('containers.named.restart', { name: item.name })" :disabled="off || !accepts(item, 'restart')" @click="emit('act', 'restart')" />
      <IconButton class="c-more size-6!" :icon="ScrollText" :size="13" :label="`${t('containers.detail.logs')}: ${item.name}`" @click="emit('logs')" />
      <IconButton class="c-more size-6!" :icon="SquareTerminal" :size="13" :label="`${t('containers.openTerminal')}: ${item.name}`" :disabled="disabled || item.state !== 'running'" @click="emit('terminal')" />
      <UiMenu :items="menu(item)" align="end"><IconButton class="size-6!" :icon="Ellipsis" :size="14" :label="t('containers.actionsOf', { name: item.name })" /></UiMenu>
    </span>
  </li>
</template>

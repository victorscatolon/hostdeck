<script setup lang="ts">
import { CalendarClock, Flag } from "@lucide/vue";
import { computed } from "vue";
import { useI18n } from "vue-i18n";
import UiSpinner from "@/components/ui/UiSpinner.vue";
import type { CardSummary } from "@/ipc/bindings/CardSummary";
import { initials, isLate, labelColor } from "@/lib/boards/cards";
import { formatDay } from "@/lib/format";
import { vTip } from "@/lib/tooltip";

const props = defineProps<{ card: CardSummary; busy: boolean; selected: boolean; dragged: boolean; /** The column has more than one status. */ showStatus: boolean }>();
const { t } = useI18n();
const late = computed(() => isLate(props.card));
const names = computed(() => props.card.assignees.map((a) => a.name).join(", "));
</script>
<template>
  <button
    type="button"
    class="flex w-full flex-col gap-1.5 rounded-md border bg-raised px-2.5 py-2 text-left hover:border-edge"
    :class="[card.flagged ? 'border-danger bg-danger-soft' : selected ? 'border-accent' : 'border-line', dragged && 'opacity-40']"
    :data-card="card.id"
    :aria-current="selected || undefined"
    :aria-busy="busy"
  >
    <span v-if="card.labels.length" class="flex flex-wrap gap-1">
      <span v-for="l in card.labels" :key="l.id" class="inline-flex max-w-full items-center gap-1 rounded-sm bg-hover px-1.5 text-2xs text-muted"><span v-if="labelColor(l.color)" class="size-2 shrink-0 rounded-[2px]" :style="{ background: labelColor(l.color)! }" aria-hidden="true" /><span class="truncate">{{ l.name || l.color }}</span></span>
    </span>
    <span class="line-clamp-3 [overflow-wrap:anywhere]"><Flag v-if="card.flagged" :size="13" class="mr-1 inline text-danger" aria-hidden="true" /><span v-if="card.flagged" class="sr-only">{{ t("boards.card.flagged") }}. </span>{{ card.title }}</span>
    <span v-if="showStatus" class="self-start rounded-sm border border-line px-1.5 text-2xs text-muted">{{ card.status.name }}</span>
    <span class="flex min-h-5 items-center gap-2 text-xs text-muted">
      <span class="shrink-0 font-mono">{{ card.key }}</span>
      <span class="min-w-0 truncate">{{ [card.cardType?.name, card.priority?.name].filter(Boolean).join(" · ") }}</span>
      <span class="flex-1" />
      <UiSpinner v-if="busy" :size="12" />
      <span v-if="card.due" class="inline-flex shrink-0 items-center gap-1" :class="late && 'font-medium text-danger'"><CalendarClock :size="12" aria-hidden="true" /><span class="sr-only">{{ t(late ? "boards.card.late" : "boards.card.due", { date: "" }) }}</span>{{ formatDay(card.due) }}</span>
      <span v-if="card.assignees.length" v-tip="names" class="flex shrink-0 -space-x-1">
        <span class="sr-only">{{ t("boards.card.assigned", { names }) }}</span>
        <span v-for="a in card.assignees.slice(0, 3)" :key="a.id" class="grid size-5 place-items-center rounded-full border border-line bg-hover text-[9px] font-semibold text-text" aria-hidden="true">{{ initials(a.name) }}</span>
      </span>
    </span>
  </button>
</template>

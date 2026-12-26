<script setup lang="ts">
import { CalendarClock, CircleCheck, Flag } from "@lucide/vue";
import { computed, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import UiEmpty from "@/components/ui/UiEmpty.vue";
import UiSearch from "@/components/ui/UiSearch.vue";
import UiSelect from "@/components/ui/UiSelect.vue";
import UiSpinner from "@/components/ui/UiSpinner.vue";
import ViewSection from "@/components/ViewSection.vue";
import { isLate, matches, noFilter } from "@/lib/boards/cards";
import { cardKey, groupCards, GROUPINGS, openFound, type Grouping, type MyCard } from "@/lib/boards/found";
import { formatDay } from "@/lib/format";
import { byOrder } from "@/lib/order";
import { useBoardNews } from "@/stores/board-news";
import { useEntities } from "@/stores/entities";
import { useUi } from "@/stores/ui";
import AccountErrors from "./AccountErrors.vue";

/** Everything assigned to the user, from all the accounts. */
const { t } = useI18n();
const store = useBoardNews();
const entities = useEntities();
const ui = useUi();
const GROUPING = "boards.grouping";
const saved = localStorage.getItem(GROUPING);
const by = ref<Grouping>(GROUPINGS.find((g) => g === saved) ?? "account");
watch(by, (now) => localStorage.setItem(GROUPING, now));
const options = computed(() => GROUPINGS.map((value) => ({ value, label: t(`boards.mine.by.${value}`) })));
const text = ref("");
const accounts = computed(() => [...entities.lists.boardAccount].sort(byOrder));
const nameOf = (id: string) => accounts.value.find((a) => a.id === id)?.name ?? "";
const shown = computed(() => (text.value.trim() ? store.cards.filter((c) => matches(c.card, { ...noFilter(), text: text.value }, null)) : store.cards));
const groups = computed(() => groupCards(shown.value, by.value, accounts.value.map((a) => a.id)));
const titleOf = (id: string) => (by.value === "account" ? nameOf(id) : t(`boards.mine.${by.value}.${id}`));
const about = (c: MyCard) => [by.value !== "account" && accounts.value.length > 1 && nameOf(c.accountId), c.place, c.card.status.name].filter(Boolean).join(" · ");
const open = (c: MyCard) => void openFound(c).catch(ui.fail);
</script>
<template>
  <AccountErrors />
  <div v-if="store.cards.length" class="mb-4 flex flex-wrap items-center gap-2">
    <UiSearch v-model="text" class="max-w-60" :label="t('boards.board.search')" />
    <UiSelect v-model="by" class="w-auto! min-w-36" :options="options" :label="t('boards.mine.group')" />
  </div>
  <p v-if="store.truncated.length" role="status" class="mb-3 text-xs text-muted">{{ t("boards.mine.truncated", { names: store.truncated.map(nameOf).join(", ") }) }}</p>
  <ViewSection v-for="g in groups" :key="g.id" :title="titleOf(g.id)">
    <ul class="border-t border-line">
      <li v-for="c in g.cards" :key="cardKey(c)" class="border-b border-line">
        <button type="button" class="flex w-full items-start gap-3 rounded-sm px-1.5 py-2 text-left hover:bg-hover focus-visible:-outline-offset-2" @click="open(c)">
          <span class="min-w-0 flex-1">
            <span class="block truncate font-semibold">{{ c.card.title }}</span>
            <span class="block truncate text-xs text-muted"><span v-if="c.card.key" class="font-mono">{{ c.card.key }}</span><template v-if="c.card.key"> · </template>{{ about(c) }}</span>
          </span>
          <span v-if="c.card.flagged" class="flex shrink-0 items-center gap-1 text-xs text-danger"><Flag :size="13" aria-hidden="true" />{{ t("boards.card.flagged") }}</span>
          <span v-if="c.card.due" class="flex shrink-0 items-center gap-1 text-xs tabular-nums" :class="isLate(c.card) ? 'font-medium text-danger' : 'text-muted'"><CalendarClock :size="13" aria-hidden="true" /><span class="sr-only">{{ t(isLate(c.card) ? "boards.card.late" : "boards.card.due", { date: "" }) }}</span>{{ formatDay(c.card.due) }}</span>
        </button>
      </li>
    </ul>
  </ViewSection>
  <p v-if="store.waiting" role="status" class="flex items-center gap-2 py-6 text-muted"><UiSpinner />{{ t("common.loading") }}</p>
  <p v-else-if="store.cards.length && !shown.length" class="py-6 text-muted">{{ t("boards.mine.noMatch") }}</p>
  <UiEmpty v-else-if="!store.cards.length && accounts.some((a) => !store.errorOf(a.id))" :icon="CircleCheck" :title="t('boards.mine.none')" :body="t('boards.mine.noneBody')" />
</template>

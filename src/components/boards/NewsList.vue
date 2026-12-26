<script setup lang="ts">
import { AtSign, Bell, CalendarClock, MessageSquare, MoveRight, UserPlus } from "@lucide/vue";
import { computed } from "vue";
import { useI18n } from "vue-i18n";
import UiEmpty from "@/components/ui/UiEmpty.vue";
import UiSpinner from "@/components/ui/UiSpinner.vue";
import { formatDay } from "@/lib/format";
import { timeAgo } from "@/lib/observe/explore-rows";
import { useBoardNews, type NewsItem } from "@/stores/board-news";
import { useEntities } from "@/stores/entities";
import { useUi } from "@/stores/ui";
import AccountErrors from "./AccountErrors.vue";

const { t } = useI18n();
const store = useBoardNews();
const entities = useEntities();
const ui = useUi();
const ICONS = { assigned: UserPlus, mentioned: AtSign, commented: MessageSquare, moved: MoveRight, due: CalendarClock };
const names = computed(() => new Map(entities.lists.boardAccount.map((a) => [a.id, a.name])));
const said = (n: NewsItem) => t(`boards.news.kind.${n.kind}`, { name: n.author.name || t("boards.history.unknown"), status: n.status, date: n.card.card.due ? formatDay(n.card.card.due) : "" });
const place = (n: NewsItem) => [n.card.card.key, n.card.place, names.value.size > 1 && names.value.get(n.accountId)].filter(Boolean).join(" · ");
</script>
<template>
  <AccountErrors />
  <div v-if="store.unread" class="mb-2 flex justify-end"><button type="button" class="btn" @click="store.markRead()">{{ t("boards.news.readAll") }}</button></div>
  <ul v-if="store.news.length" class="border-t border-line">
    <li v-for="n in store.news" :key="`${n.accountId} ${n.id}`" class="border-b border-line">
      <button type="button" class="flex w-full items-start gap-3 rounded-sm px-1.5 py-2 text-left hover:bg-hover focus-visible:-outline-offset-2" :class="n.read && 'text-muted'" @click="store.open(n).catch(ui.fail)">
        <component :is="ICONS[n.kind]" :size="15" class="mt-0.5 shrink-0" :class="n.read ? 'text-muted' : 'text-accent'" aria-hidden="true" />
        <span class="min-w-0 flex-1">
          <span class="block" :class="!n.read && 'font-semibold'"><span v-if="!n.read" class="sr-only">{{ t("boards.news.unread") }}. </span>{{ said(n) }}</span>
          <span class="block truncate">{{ n.card.card.title }}</span>
          <span class="block truncate text-xs text-muted">{{ place(n) }}</span>
        </span>
        <span v-if="n.atMs && n.kind !== 'due'" class="w-20 shrink-0 text-right text-xs text-muted">{{ timeAgo(n.atMs) }}</span>
      </button>
    </li>
  </ul>
  <p v-else-if="store.waiting" role="status" class="flex items-center gap-2 py-6 text-muted"><UiSpinner />{{ t("common.loading") }}</p>
  <UiEmpty v-else :icon="Bell" :title="t('boards.news.none')" :body="t('boards.news.noneBody')" />
</template>

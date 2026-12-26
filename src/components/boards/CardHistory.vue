<script setup lang="ts">
import { ChevronDown, ChevronRight } from "@lucide/vue";
import { onBeforeUnmount, ref, shallowRef } from "vue";
import { useI18n } from "vue-i18n";
import UiError from "@/components/ui/UiError.vue";
import UiSpinner from "@/components/ui/UiSpinner.vue";
import type { AppError } from "@/ipc/bindings/AppError";
import type { CardFieldChange } from "@/ipc/bindings/CardFieldChange";
import type { CardHistory } from "@/ipc/bindings/CardHistory";
import { boardHistory, opCancel } from "@/ipc/commands";
import { toAppError } from "@/lib/errors";
import { formatDate, formatDay } from "@/lib/format";
import { newId } from "@/lib/layout";

/** Only read when it is opened: most of the time nobody looks at it. */
const props = defineProps<{ accountId: string; boardId: string; cardId: string }>();
const { t } = useI18n();
const open = ref(false);
const history = shallowRef<CardHistory | null>(null);
const error = shallowRef<AppError | null>(null);
let current: string | null = null;

function cancel() {
  if (current) void opCancel(current).catch(() => undefined);
  current = null;
}
async function load() {
  cancel();
  const mine = (current = newId());
  error.value = null;
  try {
    const found = await boardHistory(props.accountId, props.boardId, props.cardId, mine);
    if (current === mine) history.value = found;
  } catch (e) {
    if (current === mine) error.value = toAppError(e);
  }
}
function toggle() {
  open.value = !open.value;
  if (open.value) void load();
  else cancel();
}
const nameOf = (c: CardFieldChange) => (c.kind === "other" ? c.name : t(`boards.history.${c.kind}`));
const shown = (c: CardFieldChange, value: string) => (value ? (c.kind === "due" && /^\d{4}-\d\d-\d\d$/.test(value) ? formatDay(value) : value) : "–");
onBeforeUnmount(cancel);
</script>
<template>
  <section class="mt-5" :aria-label="t('boards.card.history')">
    <h3><button type="button" class="flex items-center gap-1 font-semibold" :aria-expanded="open" @click="toggle"><component :is="open ? ChevronDown : ChevronRight" :size="14" aria-hidden="true" />{{ t("boards.card.history") }}</button></h3>
    <template v-if="open">
      <UiError v-if="error" class="mt-2" :error="error" inline @retry="load" />
      <p v-else-if="!history" role="status" class="mt-2 flex items-center gap-2 text-muted"><UiSpinner :size="13" />{{ t("common.loading") }}</p>
      <p v-else-if="!history.events.length" class="mt-1 text-muted">{{ t("boards.card.noHistory") }}</p>
      <ul v-else class="mt-1">
        <li v-for="e in history.events" :key="e.id" class="border-t border-line py-1.5 text-xs">
          <p class="text-muted"><span class="font-semibold text-text">{{ e.author.name || t("boards.history.unknown") }}</span> · {{ formatDate(e.atMs) }}</p>
          <p v-for="(c, i) in e.changes" :key="i" class="[overflow-wrap:anywhere]">{{ nameOf(c) }}<template v-if="c.kind === 'created'">{{ c.to && `: ${c.to}` }}</template><template v-else-if="c.from || c.to">: {{ shown(c, c.from) }} → {{ shown(c, c.to) }}</template></p>
        </li>
      </ul>
      <p v-if="history?.more" class="mt-1 text-xs text-muted">{{ t("boards.card.moreHistory") }}</p>
    </template>
  </section>
</template>

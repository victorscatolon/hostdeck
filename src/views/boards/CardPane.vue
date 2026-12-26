<script setup lang="ts">
import { SquareKanban } from "@lucide/vue";
import { computed, onBeforeUnmount, ref, toRef, useTemplateRef } from "vue";
import { useI18n } from "vue-i18n";
import CardPanel from "@/components/boards/CardPanel.vue";
import UiEmpty from "@/components/ui/UiEmpty.vue";
import UiError from "@/components/ui/UiError.vue";
import UiSpinner from "@/components/ui/UiSpinner.vue";
import { newLink } from "@/lib/boards/accounts";
import { useBoard } from "@/lib/boards/use-board";
import type { PaneSpec } from "@/lib/layout";
import { useBoards } from "@/stores/boards";
import { useEntities } from "@/stores/entities";
import { useTabs } from "@/stores/tabs";
import { useUi } from "@/stores/ui";

/** One card in a tab of its own, from a search, a notice or the list of my cards. */
const props = defineProps<{ leafId: string; pane: Extract<PaneSpec, { kind: "card" }>; visible: boolean; active: boolean }>();
const { t } = useI18n();
const entities = useEntities();
const store = useBoards();
const ui = useUi();
const tabs = useTabs();
const { accountId, boardId, cardId } = props.pane;
const account = computed(() => entities.lists.boardAccount.find((a) => a.id === accountId));
/** The board does not have to be in the list of the user. */
const link = computed(() => account.value && (entities.lists.boardLink.find((l) => l.accountId === accountId && l.boardId === boardId) ?? newLink(accountId, boardId, "")));
const ctx = useBoard(link, toRef(props, "visible"), cardId);
void store.loadCapabilities().catch(ui.fail);
const can = computed(() => store.can(account.value?.tool));
const summary = computed(() => ctx.cards.find((c) => c.id === cardId));

const panel = useTemplateRef<InstanceType<typeof CardPanel>>("panel");
const root = ref<HTMLElement | null>(null);
const mayLeave = async () => !panel.value?.dirty() || (await ui.confirm({ title: t("boards.card.discard"), confirmLabel: t("boards.card.discardConfirm"), danger: true }));
onBeforeUnmount(tabs.register(props.leafId, { focus: () => root.value?.focus({ preventScroll: true }), canClose: mayLeave }));
</script>
<template>
  <div ref="root" class="h-full outline-none" tabindex="-1">
    <UiEmpty v-if="!account && entities.loaded" :icon="SquareKanban" :title="t('boards.board.missing')" :body="t('boards.board.missingBody')" />
    <CardPanel v-else-if="summary" ref="panel" class="mx-auto max-w-3xl" :ctx="ctx" :summary="summary" :can="can" :fixed-labels="account?.tool === 'trello'" @close="tabs.closeLeaf(leafId)" />
    <UiError v-else-if="ctx.error" :error="ctx.error" @retry="ctx.refresh()" />
    <p v-else role="status" class="flex h-full items-center justify-center gap-2 text-muted"><UiSpinner />{{ t("common.loading") }}</p>
  </div>
</template>

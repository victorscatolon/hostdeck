<script setup lang="ts">
import { EllipsisVertical, ListChecks, Pencil, Plus, RefreshCw, Settings2, SquareKanban, Star, TextCursorInput, Trash2, X } from "@lucide/vue";
import { computed, onBeforeUnmount, reactive, useTemplateRef, watch } from "vue";
import { useI18n } from "vue-i18n";
import SegmentedTabs from "@/components/api/fields/SegmentedTabs.vue";
import TokenExpiry from "@/components/accounts/TokenExpiry.vue";
import MyCards from "@/components/boards/MyCards.vue";
import NewsList from "@/components/boards/NewsList.vue";
import IconButton from "@/components/ui/IconButton.vue";
import type { MenuItem } from "@/components/ui/types";
import UiEmpty from "@/components/ui/UiEmpty.vue";
import UiMenu from "@/components/ui/UiMenu.vue";
import UiSpinner from "@/components/ui/UiSpinner.vue";
import ViewPage from "@/components/ViewPage.vue";
import ViewSection from "@/components/ViewSection.vue";
import type { AppError } from "@/ipc/bindings/AppError";
import type { BoardAccount } from "@/ipc/bindings/BoardAccount";
import type { BoardLink } from "@/ipc/bindings/BoardLink";
import { boardTest, opCancel } from "@/ipc/commands";
import { deleteAccount, openBoard, TOOL_NAMES } from "@/lib/boards/accounts";
import { toAppError } from "@/lib/errors";
import { newId } from "@/lib/layout";
import { useDocumentVisible } from "@/lib/observe/refresh";
import { byOrder } from "@/lib/order";
import { useBoardNews } from "@/stores/board-news";
import { useEntities } from "@/stores/entities";
import { useTabs } from "@/stores/tabs";
import { useUi } from "@/stores/ui";

const props = defineProps<{ leafId: string; visible: boolean }>();
const { t } = useI18n();
const entities = useEntities();
const ui = useUi();
const attempt = (work: Promise<unknown>) => void work.catch(ui.fail);

const accounts = computed(() => [...entities.lists.boardAccount].sort(byOrder));
const links = computed(() => [...entities.lists.boardLink].sort((a, b) => Number(b.favorite) - Number(a.favorite) || byOrder(a, b)));
const accountOf = (l: BoardLink) => accounts.value.find((a) => a.id === l.accountId);
const about = (l: BoardLink) => {
  const account = accountOf(l);
  return account ? `${account.name} · ${TOOL_NAMES[account.tool]}` : "";
};
const count = (a: BoardAccount) => links.value.filter((l) => l.accountId === a.id).length;
const favorite = (l: BoardLink) => attempt(entities.save("boardLink", { ...l, favorite: !l.favorite }));
async function rename(l: BoardLink) {
  const name = (await ui.prompt({ title: t("boards.page.rename"), label: t("boards.page.renameLabel"), value: l.name, confirmLabel: t("common.save") }))?.trim();
  if (name) await entities.save("boardLink", { ...l, name });
}
const menuOf = (l: BoardLink): MenuItem[] => [
  { label: t("boards.page.rename"), icon: TextCursorInput, run: () => attempt(rename(l)) },
  { label: t("boards.page.hide"), icon: X, run: () => attempt(entities.remove("boardLink", l.id)) },
];
const choices = computed<MenuItem[]>(() => accounts.value.map((a) => ({ label: a.name, run: () => ui.open("boardPick", { accountId: a.id }) })));

const news = useBoardNews();
const views = computed(() => (["boards", "mine", "news"] as const).map((id) => ({ id, label: t(`boards.view.${id}`), mark: id === "news" ? news.unread : null })));
const windowVisible = useDocumentVisible();
let leave: (() => void) | null = null;
watch(
  () => props.visible && windowVisible.value && news.view !== "boards",
  (now) => {
    leave?.();
    leave = now ? news.show() : null;
  },
  { immediate: true },
);

interface Test {
  opId: string | null;
  ok?: string;
  error?: AppError;
}
const tests = reactive(new Map<string, Test>());
async function test(a: BoardAccount) {
  const opId = newId();
  tests.set(a.id, { opId });
  let result: Test;
  try {
    result = { opId: null, ok: (await boardTest(a, null, opId)).name };
  } catch (e) {
    result = { opId: null, error: toAppError(e) };
  }
  if (tests.get(a.id)?.opId === opId) tests.set(a.id, result);
}
const first = useTemplateRef<HTMLButtonElement>("first");
const unregister = useTabs().register(props.leafId, { focus: () => first.value?.focus() });
onBeforeUnmount(() => {
  leave?.();
  unregister();
  for (const { opId } of tests.values()) if (opId) void opCancel(opId).catch(() => undefined);
});
</script>
<template>
  <ViewPage :title="t('nav.boards')" :body="news.view === 'boards' ? t('boards.page.body') : undefined" :empty="entities.loaded && !accounts.length">
    <template #empty>
      <UiEmpty fill :icon="SquareKanban" :title="t('boards.page.none')" :body="t('boards.page.noneBody')">
        <button ref="first" type="button" class="btn btn-primary" @click="ui.open('boardAccount', {})"><Plus :size="14" aria-hidden="true" />{{ t("boards.account.new") }}</button>
      </UiEmpty>
    </template>
    <template #start><SegmentedTabs v-model="news.view" :items="views" :label="t('nav.boards')" /></template>
    <template #actions>
      <IconButton v-if="news.view !== 'boards'" :icon="RefreshCw" :disabled="news.busy" :label="t('boards.board.refresh')" @click="news.refresh()" />
      <IconButton :icon="Settings2" :label="t('boards.settings.title')" @click="ui.open('boardSettings', {})" />
    </template>
    <MyCards v-if="news.view === 'mine'" />
    <NewsList v-else-if="news.view === 'news'" />
    <template v-else>
    <ViewSection :title="t('boards.page.list')">
      <template #actions>
        <button v-if="accounts.length === 1" type="button" class="btn" @click="ui.open('boardPick', { accountId: accounts[0].id })"><ListChecks :size="14" aria-hidden="true" />{{ t("boards.page.choose") }}</button>
        <UiMenu v-else-if="accounts.length" :items="choices" align="end"><button type="button" class="btn"><ListChecks :size="14" aria-hidden="true" />{{ t("boards.page.choose") }}</button></UiMenu>
      </template>
      <UiEmpty v-if="entities.loaded && !links.length" small class="max-w-none! rounded-md border border-dashed border-line" :title="t('boards.page.noBoards')" :body="t('boards.page.noBoardsBody')" />
      <ul v-else class="border-t border-line">
        <li v-for="l in links" :key="l.id" class="flex items-center gap-1 border-b border-line py-1.5">
          <IconButton :icon="Star" :size="14" :class="l.favorite && 'text-accent! [&_svg]:fill-current'" :aria-pressed="l.favorite" class="bg-transparent!" :label="t(l.favorite ? 'boards.page.unfavorite' : 'boards.page.favorite', { name: l.name })" @click="favorite(l)" />
          <button type="button" class="group flex min-w-0 flex-1 flex-wrap items-baseline gap-x-3 rounded-sm px-1.5 py-1 text-left" @click="openBoard(l.id)"><span class="min-w-0 truncate font-semibold group-hover:underline">{{ l.name }}</span><span class="text-xs text-muted">{{ about(l) }}</span></button>
          <UiMenu :items="menuOf(l)" align="end"><IconButton :icon="EllipsisVertical" :size="14" :label="t('boards.page.menuOf', { name: l.name })" /></UiMenu>
        </li>
      </ul>
    </ViewSection>
    <ViewSection :title="t('boards.page.accounts')" :body="t('boards.page.accountsBody')">
      <template #actions><button ref="first" type="button" class="btn" @click="ui.open('boardAccount', {})"><Plus :size="14" aria-hidden="true" />{{ t("boards.account.new") }}</button></template>
      <ul class="border-t border-line">
        <li v-for="a in accounts" :key="a.id" class="border-b border-line py-2">
          <div class="flex items-center gap-3">
            <SquareKanban :size="18" :stroke-width="1.5" class="shrink-0 text-muted" aria-hidden="true" />
            <div class="min-w-0 flex-1">
              <p class="flex flex-wrap items-baseline gap-x-2"><span class="truncate font-semibold">{{ a.name }}</span><span class="shrink-0 text-xs text-muted">{{ TOOL_NAMES[a.tool] }}</span><TokenExpiry class="text-xs" :date="a.expiresAt" /></p>
              <p v-if="a.url" class="truncate font-mono text-xs text-muted">{{ a.url }}</p>
            </div>
            <span class="hidden w-28 shrink-0 text-right text-xs text-muted @2xl:block">{{ t("boards.page.boards", { n: count(a) }, count(a)) }}</span>
            <div class="flex shrink-0 items-center gap-0.5">
              <button type="button" class="btn mr-1" :disabled="!!tests.get(a.id)?.opId" :aria-label="t('boards.page.testOf', { name: a.name })" @click="test(a)"><UiSpinner v-if="tests.get(a.id)?.opId" :size="12" />{{ t("boards.page.test") }}</button>
              <IconButton :icon="ListChecks" :size="14" :label="t('boards.page.chooseOf', { name: a.name })" @click="ui.open('boardPick', { accountId: a.id })" />
              <IconButton :icon="Pencil" :size="14" :label="t('boards.account.edit', { name: a.name })" @click="ui.open('boardAccount', { value: a })" />
              <IconButton :icon="Trash2" :size="14" :label="t('boards.account.deleteOf', { name: a.name })" @click="attempt(deleteAccount(a))" />
            </div>
          </div>
          <p v-if="tests.get(a.id)?.ok !== undefined" role="status" class="mt-1 pl-[30px] text-xs text-accent">{{ t("accounts.connectedAs", { user: tests.get(a.id)!.ok }) }}</p>
          <p v-else-if="tests.get(a.id)?.error" role="alert" class="selectable mt-1 pl-[30px] text-xs [overflow-wrap:anywhere]"><span class="font-medium text-danger">{{ t(`errors.${tests.get(a.id)!.error!.code}.title`) }}</span> <span class="text-muted">{{ t(`errors.${tests.get(a.id)!.error!.code}.action`) }} {{ tests.get(a.id)!.error!.message }}</span></p>
        </li>
      </ul>
    </ViewSection>
    </template>
  </ViewPage>
</template>

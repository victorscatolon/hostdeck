<script setup lang="ts">
import { ExternalLink, Flag, GitBranch, Pencil, X } from "@lucide/vue";
import { openUrl } from "@tauri-apps/plugin-opener";
import { computed, nextTick, onBeforeUnmount, ref, shallowRef, useTemplateRef, watch } from "vue";
import { useI18n } from "vue-i18n";
import { isAndroid } from "@/lib/platform";
import IconButton from "@/components/ui/IconButton.vue";
import UiError from "@/components/ui/UiError.vue";
import UiField from "@/components/ui/UiField.vue";
import UiSelect from "@/components/ui/UiSelect.vue";
import UiSpinner from "@/components/ui/UiSpinner.vue";
import type { AppError } from "@/ipc/bindings/AppError";
import type { BoardCapabilities } from "@/ipc/bindings/BoardCapabilities";
import type { Card } from "@/ipc/bindings/Card";
import type { CardChild } from "@/ipc/bindings/CardChild";
import type { CardChange } from "@/ipc/bindings/CardChange";
import type { CardSummary } from "@/ipc/bindings/CardSummary";
import type { NamedItem } from "@/ipc/bindings/NamedItem";
import { boardCard, boardComment, boardLabels, boardPeople, boardPriorities, opCancel } from "@/ipc/commands";
import { difference, laneOf } from "@/lib/boards/cards";
import { targetOf, type BoardContext } from "@/lib/boards/use-board";
import { toAppError } from "@/lib/errors";
import { formatDate } from "@/lib/format";
import { newId } from "@/lib/layout";
import { useSubmit } from "@/lib/use-form";
import { useBoards } from "@/stores/boards";
import { useUi } from "@/stores/ui";
import CardAttachments from "./CardAttachments.vue";
import CardChecklists from "./CardChecklists.vue";
import CardChildren from "./CardChildren.vue";
import CardHistory from "./CardHistory.vue";
import CardMarkdown from "./CardMarkdown.vue";
import CommentArea from "./CommentArea.vue";
import PickList from "./PickList.vue";

/** One card open beside the board. Each field is saved by itself. */
const props = defineProps<{ ctx: BoardContext; summary: CardSummary; can: BoardCapabilities; /** The tool does not have free labels. */ fixedLabels: boolean }>();
const emit = defineEmits<{ close: []; open: [cardId: string] }>();
const { t } = useI18n();
const ui = useUi();
const store = useBoards();
const link = props.ctx.link!;
const { accountId, boardId } = link;
const cardId = props.summary.id;

const card = shallowRef<Card | null>(null);
const error = shallowRef<AppError | null>(null);
const loading = ref(false);
let current: string | null = null;
async function load() {
  if (current) void opCancel(current).catch(() => undefined);
  const mine = (current = newId());
  loading.value = true;
  try {
    const found = await boardCard(accountId, boardId, cardId, mine);
    if (current !== mine) return;
    card.value = found;
    error.value = null;
  } catch (e) {
    if (current === mine) error.value = toAppError(e);
  } finally {
    if (current === mine) {
      current = null;
      loading.value = false;
    }
  }
}
void load();
// Someone else changed it, or a change of ours was saved.
watch(
  () => props.summary.updatedMs,
  (now) => now !== null && now !== card.value?.summary.updatedMs && void load(),
);
onBeforeUnmount(() => current && void opCancel(current).catch(() => undefined));

const busy = computed(() => props.ctx.busy.has(cardId));
/** Says whether it was saved; the failure is a notice, and the field goes back to what it was. */
async function save(change: CardChange): Promise<boolean> {
  try {
    await props.ctx.edit(props.summary, change);
    return true;
  } catch (e) {
    ui.fail(e);
    return false;
  }
}

// Fields
const editTitle = ref<string | null>(null);
async function saveTitle() {
  const value = editTitle.value?.trim();
  if (editTitle.value === null) return;
  if (!value || value === props.summary.title) return void (editTitle.value = null);
  if (await save({ type: "title", value })) editTitle.value = null;
}
/** In tools where the state depends on the type of the card, what is chosen is the column. */
const shownStatus = computed(() => {
  const { status, columnId } = props.summary;
  const columns = props.ctx.board?.columns ?? [];
  if (columns.some((c) => c.statuses.some((s) => s.id === status.id))) return status.id;
  return columns.find((c) => c.id === columnId)?.statuses.at(0)?.id ?? status.id;
});
const lanes = computed(() => props.ctx.board?.lanes ?? []);
const toLane = (laneId: string) => props.summary.columnId !== null && void props.ctx.move(cardId, targetOf(props.summary.columnId, { laneId }));
const statusOptions = computed(() => {
  const columns = props.ctx.board?.columns ?? [];
  const all = columns.flatMap((c) => c.statuses.map((s) => ({ value: s.id, label: c.statuses.length > 1 || c.name !== s.name ? `${c.name} · ${s.name}` : s.name })));
  const { status } = props.summary;
  return all.some((o) => o.value === shownStatus.value) ? all : [{ value: status.id, label: status.name, disabled: true }, ...all];
});
function moveTo(statusId: string) {
  const column = props.ctx.board?.columns.find((c) => c.statuses.some((s) => s.id === statusId));
  if (column && statusId !== shownStatus.value) void props.ctx.move(cardId, targetOf(column.id, { statusId }));
}
const priorities = shallowRef<NamedItem[]>([]);
if (props.can.priorities) void boardPriorities(accountId, boardId, newId()).then((found) => (priorities.value = found), () => undefined);
const priorityOptions = computed(() => {
  const all = priorities.value.map((p) => ({ value: p.id, label: p.name }));
  const { priority } = props.summary;
  return priority && !all.some((o) => o.value === priority.id) ? [{ value: priority.id, label: priority.name }, ...all] : all;
});
const sprintOptions = computed(() => {
  const all = (props.ctx.board?.sprints ?? []).map((s) => ({ value: s.id, label: s.state === "future" ? t("boards.board.future", { name: s.name }) : s.name }));
  return [...all, { value: "", label: t("boards.board.backlog") }];
});
const loadPeople = (text: string, op: string) => boardPeople(accountId, boardId, text, op);
const loadLabels = (text: string, op: string) => boardLabels(accountId, boardId, text, op);

// Description
const draft = ref<{ text: string; before: string } | null>(null);
const describing = useSubmit();
const area = useTemplateRef<HTMLTextAreaElement>("area");
async function editDescription() {
  const { markdown } = card.value!.description;
  draft.value = { text: markdown, before: markdown };
  await nextTick();
  area.value?.focus();
}
const saveDescription = () =>
  void describing.submit(async () => {
    const { text, before } = draft.value!;
    await props.ctx.edit(props.summary, { type: "description", markdown: text, before });
    if (card.value) card.value = { ...card.value, description: { ...card.value.description, markdown: text } };
    draft.value = null;
    void load();
  });

// Comments
const commenting = useSubmit();
const draftKey = `${accountId} ${cardId}`;
const comment = computed({ get: () => store.drafts.get(draftKey) ?? "", set: (v) => (v ? store.drafts.set(draftKey, v) : store.drafts.delete(draftKey)) });
const send = () => {
  const text = comment.value;
  if (!text.trim()) return;
  void commenting.submit(async () => {
    const sent = await boardComment(accountId, cardId, text);
    if (comment.value === text) comment.value = "";
    if (card.value) card.value = { ...card.value, comments: [...card.value.comments, sent] };
  });
};
/** Parts of the card that change by themselves. */
const part = <K extends "checklists" | "children" | "attachments">(key: K) =>
  computed({ get: () => card.value![key], set: (value: Card[K]) => (card.value = { ...card.value!, [key]: value }) });
const checklists = part("checklists");
const children = part("children");
const attachments = part("attachments");
/** One on this board opens here, and the others in the browser. */
function openChild(child: CardChild) {
  if (props.ctx.cards.some((c) => c.id === child.id)) emit("open", child.id);
  else if (child.url) void openUrl(child.url).catch(ui.fail);
}
const open = () => props.summary.url && void openUrl(props.summary.url).catch(ui.fail);

/** Something typed was not saved yet. */
defineExpose({ dirty: () => draft.value !== null && draft.value.text !== draft.value.before });
</script>
<template>
  <section class="flex h-full min-h-0 flex-col" :aria-label="summary.key || summary.title">
    <header class="flex shrink-0 items-center gap-1 border-b border-line py-1 pl-4 pr-1.5">
      <span class="selectable font-mono text-xs text-muted">{{ summary.key }}</span>
      <span class="min-w-0 truncate pl-1 text-xs text-muted">{{ summary.cardType?.name }}</span>
      <UiSpinner v-if="loading || busy" :size="13" class="ml-1" />
      <span class="flex-1" />
      <IconButton :icon="Flag" :size="14" :aria-pressed="summary.flagged" :disabled="busy" :class="summary.flagged && 'text-danger!'" :label="t(can.flag === 'native' ? (summary.flagged ? 'boards.card.unflag' : 'boards.card.flag') : summary.flagged ? 'boards.card.unflagLabel' : 'boards.card.flagLabel')" @click="save({ type: 'flag', on: !summary.flagged })" />
      <IconButton v-if="!isAndroid" :icon="GitBranch" :size="14" :label="t('boards.branch.open')" @click="ui.open('boardBranch', { accountId, boardId, card: summary })" />
      <IconButton v-if="summary.url" :icon="ExternalLink" :size="14" :label="t('boards.board.open')" @click="open" />
      <IconButton :icon="X" :size="15" :label="t('boards.card.close')" @click="emit('close')" />
    </header>
    <div class="min-h-0 flex-1 overflow-y-auto px-4 py-3">
      <input v-if="editTitle !== null" v-model="editTitle" type="text" class="field h-8! text-base font-semibold" :aria-label="t('boards.card.title')" autofocus @vue:mounted="($event: any) => $event.el.focus()" @keydown.enter.prevent="saveTitle" @keydown.esc.stop="editTitle = null" @blur="saveTitle" />
      <h2 v-else class="group flex items-start gap-1 text-base font-semibold"><span class="selectable min-w-0 [overflow-wrap:anywhere]">{{ summary.title }}</span><IconButton :icon="Pencil" :size="13" class="-my-1" :label="`${t('common.edit')}: ${t('boards.card.title')}`" @click="editTitle = summary.title" /></h2>
      <p v-if="summary.parent" class="mt-0.5 text-xs text-muted">{{ t("boards.card.parent") }} {{ summary.parent.name }}</p>
      <div class="mt-3 grid grid-cols-2 gap-x-3 gap-y-2.5">
        <UiField v-slot="{ id }" :label="t('boards.card.status')"><UiSelect :id="id" :model-value="shownStatus" :options="statusOptions" :disabled="busy" @update:model-value="moveTo" /></UiField>
        <UiField v-slot="{ id }" :label="t(can.manyAssignees ? 'boards.card.assignees' : 'boards.card.assignee')"><PickList :id="id" :many="can.manyAssignees" :model-value="summary.assignees" :disabled="busy" :label="t('boards.card.assignee')" :placeholder="t('boards.board.nobody')" :load="loadPeople" @update:model-value="save({ type: 'assignees', ...difference(summary.assignees, $event) })" /></UiField>
        <UiField v-if="lanes.length && summary.columnId !== null" v-slot="{ id }" :label="t('boards.card.lane')"><UiSelect :id="id" :model-value="laneOf(summary, lanes) ?? ''" :options="lanes.map((l) => ({ value: l.id, label: l.name || t('boards.board.defaultLane') }))" :disabled="busy" @update:model-value="toLane" /></UiField>
        <UiField v-if="can.priorities && priorityOptions.length" v-slot="{ id }" :label="t('boards.card.priority')"><UiSelect :id="id" :model-value="summary.priority?.id ?? ''" :options="priorityOptions" :placeholder="t('boards.card.noneF')" :disabled="busy" @update:model-value="save({ type: 'priority', id: $event })" /></UiField>
        <UiField v-if="can.sprints && ctx.board?.sprints.length" v-slot="{ id }" :label="t('boards.card.sprint')"><UiSelect :id="id" :model-value="summary.sprintId ?? ''" :options="sprintOptions" :disabled="busy" @update:model-value="save({ type: 'sprint', id: $event || null })" /></UiField>
        <UiField v-slot="{ id }" :label="t('boards.card.dueDate')"><input :id="id" type="date" class="field" :value="summary.due ?? ''" :disabled="busy" @change="save({ type: 'due', date: ($event.target as HTMLInputElement).value || null })" /></UiField>
        <UiField v-slot="{ id }" :label="t('boards.card.labels')"><PickList :id="id" many :free="!fixedLabels" :model-value="summary.labels" :disabled="busy" :label="t('boards.card.labels')" :placeholder="t('boards.card.noneF')" :load="loadLabels" @update:model-value="save({ type: 'labels', ...difference(summary.labels, $event) })" /></UiField>
      </div>
      <UiError v-if="error && !card" class="mt-4" :error="error" :title="t('boards.card.failed')" inline @retry="load" />
      <p v-else-if="!card" role="status" class="mt-6 flex items-center gap-2 text-muted"><UiSpinner />{{ t("common.loading") }}</p>
      <template v-else>
        <section class="mt-5" :aria-label="t('boards.card.description')">
          <header class="mb-1 flex items-center gap-1"><h3 class="font-semibold">{{ t("boards.card.description") }}</h3><IconButton v-if="card.description.editable && !draft" :icon="Pencil" :size="13" :label="t('boards.card.editDescription')" @click="editDescription" /></header>
          <form v-if="draft" class="flex flex-col gap-2" @submit.prevent="saveDescription">
            <textarea ref="area" v-model="draft.text" class="field" rows="10" :aria-label="t('boards.card.description')" @keydown.ctrl.enter.prevent="saveDescription" @keydown.meta.enter.prevent="saveDescription" @keydown.esc.stop />
            <UiError v-if="describing.error.value" :error="describing.error.value" inline />
            <div class="flex justify-end gap-2"><button type="button" class="btn" @click="draft = null">{{ t("common.cancel") }}</button><button type="submit" class="btn btn-primary" :disabled="describing.busy.value">{{ t("common.save") }}</button></div>
          </form>
          <template v-else>
            <p v-if="!card.description.editable" class="mb-1 text-xs text-muted">{{ t("boards.card.locked") }}</p>
            <CardMarkdown v-if="card.description.markdown.trim()" :text="card.description.markdown" />
            <p v-else class="text-muted">{{ t("boards.card.noDescription") }}</p>
          </template>
        </section>
        <CardChecklists v-if="can.checklists" v-model="checklists" :account-id="accountId" :card-id="cardId" />
        <CardChildren v-if="can.subtasks" v-model="children" :account-id="accountId" :board-id="boardId" :card-id="cardId" @open="openChild" />
        <CardAttachments v-model="attachments" :account-id="accountId" :board-id="boardId" :card-id="cardId" />
        <section class="mt-5" :aria-label="t('boards.card.comments')">
          <h3 class="mb-1 font-semibold">{{ t("boards.card.comments") }}</h3>
          <p v-if="card.moreComments" class="mb-2 text-xs text-muted">{{ t("boards.card.moreComments") }}</p>
          <p v-if="!card.comments.length" class="text-muted">{{ t("boards.card.noComments") }}</p>
          <ul class="flex flex-col">
            <li v-for="c in card.comments" :key="c.id" class="border-t border-line py-2">
              <p class="text-xs text-muted"><span class="font-semibold text-text">{{ c.author.name }}</span><template v-if="c.mine"> ({{ t("boards.card.you") }})</template> · {{ formatDate(c.createdMs) }}<template v-if="c.edited"> · {{ t("boards.card.edited") }}</template></p>
              <CardMarkdown :text="c.text.markdown" />
            </li>
          </ul>
          <form class="mt-2 flex flex-col gap-2" @submit.prevent="send">
            <CommentArea v-model="comment" :label="t('boards.card.commentLabel')" :people="loadPeople" @send="send" />
            <UiError v-if="commenting.error.value" :error="commenting.error.value" inline />
            <div class="flex items-center gap-2"><span class="flex-1 text-xs text-faint">{{ t("boards.card.commentHint") }}</span><button type="submit" class="btn" :disabled="commenting.busy.value || !comment.trim()"><UiSpinner v-if="commenting.busy.value" :size="13" />{{ t("boards.card.comment") }}</button></div>
          </form>
        </section>
        <CardHistory :account-id="accountId" :board-id="boardId" :card-id="cardId" />
        <p v-if="card.reporter" class="mt-4 text-xs text-muted">{{ t("boards.card.reporter", { name: card.reporter.name, date: formatDate(card.createdMs) }) }}</p>
      </template>
    </div>
  </section>
</template>

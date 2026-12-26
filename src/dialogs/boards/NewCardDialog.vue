<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, ref, shallowRef, useTemplateRef, watch } from "vue";
import { useI18n } from "vue-i18n";
import CardFields from "@/components/boards/CardFields.vue";
import PickList from "@/components/boards/PickList.vue";
import UiDialog from "@/components/ui/UiDialog.vue";
import UiError from "@/components/ui/UiError.vue";
import UiField from "@/components/ui/UiField.vue";
import UiSelect from "@/components/ui/UiSelect.vue";
import UiSpinner from "@/components/ui/UiSpinner.vue";
import type { AppError } from "@/ipc/bindings/AppError";
import type { CardField } from "@/ipc/bindings/CardField";
import type { CardFieldValue } from "@/ipc/bindings/CardFieldValue";
import type { CardTypeInfo } from "@/ipc/bindings/CardTypeInfo";
import type { NamedItem } from "@/ipc/bindings/NamedItem";
import type { NewCard } from "@/ipc/bindings/NewCard";
import { boardCardCreate, boardCardTypes, boardLabels, boardNewCardFields, boardPeople, boardPriorities, opCancel } from "@/ipc/commands";
import { sprintForNew } from "@/lib/boards/cards";
import { isFilled } from "@/lib/boards/fields";
import { targetOf } from "@/lib/boards/use-board";
import { toAppError } from "@/lib/errors";
import { newId } from "@/lib/layout";
import { useSubmit } from "@/lib/use-form";
import { useBoards } from "@/stores/boards";
import { useEntities } from "@/stores/entities";
import { useUi, type DialogMap } from "@/stores/ui";

const props = defineProps<DialogMap["boardCardNew"]>();
const emit = defineEmits<{ close: [] }>();
const { t } = useI18n();
const entities = useEntities();
const ui = useUi();
const reading = useSubmit();
const saving = useSubmit();
const { accountId, boardId } = props.link;
const tool = entities.lists.boardAccount.find((a) => a.id === accountId)?.tool;
const can = computed(() => useBoards().can(tool));

// What can be created here
const types = shallowRef<CardTypeInfo[] | null>(null);
const priorities = shallowRef<NamedItem[]>([]);
const SEPARATOR = "\u0000";
const keyOf = (x: CardTypeInfo) => `${x.project.id}${SEPARATOR}${x.cardType.id}`;
const typeKey = ref("");
const type = computed(() => types.value?.find((x) => keyOf(x) === typeKey.value));
const typeOptions = computed(() => {
  const many = new Set(types.value?.map((x) => x.project.id)).size > 1;
  return (types.value ?? []).map((x) => ({ value: keyOf(x), label: many ? `${x.project.name} · ${x.cardType.name}` : x.cardType.name }));
});
const ops = new Set<string>();
async function reads<T>(work: (opId: string) => Promise<T>): Promise<T> {
  const opId = newId();
  ops.add(opId);
  try {
    return await work(opId);
  } finally {
    ops.delete(opId);
  }
}
onBeforeUnmount(() => ops.forEach((id) => void opCancel(id).catch(() => undefined)));
const load = () =>
  void reading.submit(async () => {
    const found = await reads((op) => boardCardTypes(accountId, boardId, op));
    types.value = found;
    const last = found.find((x) => x.project.id === props.link.lastProjectId && x.cardType.id === props.link.lastTypeId);
    const start = last ?? found.at(0);
    typeKey.value = start ? keyOf(start) : "";
    // Without the list the card is still created, with the default of the tool.
    if (can.value.priorities) priorities.value = await reads((op) => boardPriorities(accountId, boardId, op)).catch(() => []);
  });
load();

/** Required by the type, beyond what the form already has. */
const fields = shallowRef<CardField[] | null>(null);
const fieldsError = shallowRef<AppError | null>(null);
const values = ref<Record<string, CardFieldValue>>({});
async function loadFields() {
  const now = type.value;
  fields.value = fieldsError.value = null;
  if (!now) return;
  try {
    const found = await reads((op) => boardNewCardFields(accountId, now.project.id, now.cardType.id, op));
    if (type.value !== now) return;
    fields.value = found;
    values.value = Object.fromEntries(Object.entries(values.value).filter(([id]) => found.some((f) => f.id === id)));
  } catch (e) {
    if (type.value === now) fieldsError.value = toAppError(e);
  }
}
watch(type, () => void loadFields());

// Form
const title = ref("");
const description = ref("");
const people = ref<NamedItem[]>([]);
const labels = ref<NamedItem[]>([]);
const priority = ref("");
const due = ref("");
const touched = ref(false);
const columns = props.board.columns.filter((c) => c.statuses.length);
const columnId = ref((columns.find((c) => c.id === props.columnId) ?? columns.at(0))?.id ?? "");
const column = computed(() => columns.find((c) => c.id === columnId.value));
const statusId = ref("");
watch(columnId, () => (statusId.value = ""));
const statusOptions = computed(() => [{ value: "", label: t("boards.newCard.anyStatus") }, ...(column.value?.statuses ?? []).map((s) => ({ value: s.id, label: s.name }))]);
const choice = sprintForNew(props.board.sprints, props.sprintId, props.link);
const sprint = ref(choice.id ?? "");
const sprintOptions = [...props.board.sprints.map((s) => ({ value: s.id, label: s.state === "future" ? t("boards.board.future", { name: s.name }) : s.name })), { value: "", label: t("boards.board.backlog") }];
const priorityOptions = computed(() => [{ value: "", label: t("boards.card.noneF") }, ...priorities.value.map((p) => ({ value: p.id, label: p.name }))]);

const loadPeople = (text: string, op: string) => boardPeople(accountId, boardId, text, op);
const loadLabels = (text: string, op: string) => boardLabels(accountId, boardId, text, op);
const valid = computed(() => !!title.value.trim() && !!type.value && !!column.value && !!fields.value && isFilled(fields.value, values.value));
/** The answer was lost: the card may exist. */
const unsure = computed(() => saving.error.value?.code === "timeout" || saving.error.value?.code === "network");
const another = ref(false);
const titleField = useTemplateRef<HTMLInputElement>("titleField");
/** The place, the type and the people stay: whoever creates several usually repeats them. */
async function again() {
  title.value = "";
  description.value = "";
  touched.value = false;
  await nextTick();
  titleField.value?.focus();
}
const save = () => {
  touched.value = true;
  if (!valid.value) return;
  void saving.submit(async () => {
    const { project, cardType } = type.value!;
    const target = targetOf(columnId.value, { statusId: statusId.value || null });
    const card: NewCard = {
      projectId: project.id, typeId: cardType.id, title: title.value.trim(), description: description.value, assigneeIds: people.value.map((p) => p.id), labelIds: labels.value.map((l) => l.id),
      priorityId: priority.value || null, due: due.value || null, sprintId: sprint.value || null, target, fields: values.value, allowDone: false,
    };
    const result = await boardCardCreate(accountId, boardId, card);
    // From here on the card exists: nothing below can look like it was not created.
    const now = entities.lists.boardLink.find((l) => l.id === props.link.id);
    if (now) void entities.save("boardLink", { ...now, lastProjectId: project.id, lastTypeId: cardType.id, lastSprintId: sprint.value || now.lastSprintId }).catch(ui.fail);
    props.onCreated(result, { cardId: result.card.id, target, fields: values.value, allowDone: false, nextId: null });
    // A card that stopped on the way opens a question of its own.
    if (another.value && !result.stop) await again();
    else emit("close");
  });
};
</script>
<template>
  <UiDialog :title="t('boards.newCard.title')" :description="link.name" :width="600" @close="emit('close')">
    <p v-if="reading.busy.value && !types" role="status" class="flex items-center gap-2 py-6 text-muted"><UiSpinner />{{ t("common.loading") }}</p>
    <UiError v-else-if="reading.error.value" :error="reading.error.value" inline @retry="load" />
    <p v-else-if="!types?.length" class="py-4 text-muted">{{ t("boards.newCard.noTypes") }}</p>
    <form v-else id="board-card-form" class="flex flex-col gap-3" novalidate @submit.prevent="save">
      <UiField v-slot="{ id, invalid }" :label="t('boards.card.title')" :error="touched && !title.trim() ? t('form.required') : null"><input :id="id" ref="titleField" v-model="title" autofocus type="text" class="field" autocomplete="off" :aria-invalid="invalid" /></UiField>
      <div class="grid grid-cols-2 gap-x-4 gap-y-3">
        <UiField v-if="can.cardTypes" v-slot="{ id }" :label="t('boards.newCard.type')"><UiSelect :id="id" v-model="typeKey" :options="typeOptions" /></UiField>
        <UiField v-if="can.sprints && board.sprints.length" v-slot="{ id }" :label="t('boards.card.sprint')" :hint="choice.lost ? t('boards.newCard.sprintLost') : undefined"><UiSelect :id="id" v-model="sprint" :options="sprintOptions" /></UiField>
        <UiField v-slot="{ id }" :label="t('boards.newCard.column')"><UiSelect :id="id" v-model="columnId" :options="columns.map((c) => ({ value: c.id, label: c.name }))" /></UiField>
        <UiField v-if="(column?.statuses.length ?? 0) > 1" v-slot="{ id }" :label="t('boards.card.status')"><UiSelect :id="id" v-model="statusId" :options="statusOptions" /></UiField>
        <UiField v-slot="{ id }" :label="t(can.manyAssignees ? 'boards.card.assignees' : 'boards.card.assignee')"><PickList :id="id" v-model="people" :many="can.manyAssignees" :label="t('boards.card.assignee')" :placeholder="t('boards.board.nobody')" :load="loadPeople" /></UiField>
        <UiField v-if="can.priorities && priorities.length" v-slot="{ id }" :label="t('boards.card.priority')"><UiSelect :id="id" v-model="priority" :options="priorityOptions" /></UiField>
        <UiField v-slot="{ id }" :label="t('boards.card.labels')"><PickList :id="id" v-model="labels" many :free="tool !== 'trello'" :label="t('boards.card.labels')" :placeholder="t('boards.card.noneF')" :load="loadLabels" /></UiField>
        <UiField v-slot="{ id }" :label="t('boards.card.dueDate')"><input :id="id" v-model="due" type="date" class="field" /></UiField>
      </div>
      <p v-if="type && !fields && !fieldsError" role="status" class="flex items-center gap-2 text-muted"><UiSpinner :size="13" />{{ t("common.loading") }}</p>
      <UiError v-else-if="fieldsError" :error="fieldsError" inline @retry="loadFields" />
      <CardFields v-else-if="fields?.length" v-model="values" :fields="fields" :account-id="accountId" :board-id="boardId" :touched="touched" />
      <UiField v-slot="{ id, describedby }" :label="t('boards.newCard.description')" optional :hint="t('boards.newCard.descriptionHint')"><textarea :id="id" v-model="description" class="field" rows="5" :aria-describedby="describedby" /></UiField>
      <UiError v-if="saving.error.value" :error="saving.error.value" :action="unsure ? t('boards.newCard.unsure') : undefined" inline />
    </form>
    <template #footer>
      <label v-if="types?.length" class="mr-auto flex items-center gap-2 text-muted"><input v-model="another" type="checkbox" />{{ t("boards.newCard.another") }}</label>
      <button type="button" class="btn" @click="emit('close')">{{ t("common.cancel") }}</button>
      <button type="submit" form="board-card-form" class="btn btn-primary" :disabled="saving.busy.value || !types?.length || !fields"><UiSpinner v-if="saving.busy.value" />{{ t("boards.newCard.create") }}</button>
    </template>
  </UiDialog>
</template>

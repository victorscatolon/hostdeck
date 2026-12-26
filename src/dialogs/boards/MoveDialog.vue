<script setup lang="ts">
import { computed, ref, shallowRef } from "vue";
import { useI18n } from "vue-i18n";
import CardFields from "@/components/boards/CardFields.vue";
import UiDialog from "@/components/ui/UiDialog.vue";
import UiError from "@/components/ui/UiError.vue";
import UiSpinner from "@/components/ui/UiSpinner.vue";
import type { CardTransition } from "@/ipc/bindings/CardTransition";
import type { MoveRequest } from "@/ipc/bindings/MoveRequest";
import { boardMove } from "@/ipc/commands";
import { pathOf } from "@/lib/boards/cards";
import { isFilled } from "@/lib/boards/fields";
import { useSubmit } from "@/lib/use-form";
import type { DialogMap } from "@/stores/ui";

/** A card that stopped on the way to a column: what is missing, and goes on from there. */
const props = defineProps<DialogMap["boardMove"]>();
const emit = defineEmits<{ close: [] }>();
const { t } = useI18n();
const moving = useSubmit();
const card = shallowRef(props.card);
const stop = shallowRef(props.stop);
const walked = shallowRef<CardTransition[]>([]);
const request = ref<MoveRequest>(structuredClone(props.request));
const nextId = ref("");
const touched = ref(false);
const column = computed(() => props.columns.find((c) => c.id === props.request.target.columnId)?.name ?? "");
const ready = computed(() => {
  const now = stop.value;
  if (now.type === "choose") return !!nextId.value;
  return now.type !== "fields" || isFilled(now.transition.fields, request.value.fields);
});
const go = () => {
  touched.value = true;
  if (!ready.value) return;
  const now = stop.value;
  if (now.type === "choose") request.value.nextId = nextId.value;
  if (now.type === "fields") request.value.nextId = now.transition.id;
  if (now.type === "failed") request.value.nextId = null;
  if (now.type === "confirmDone") request.value.allowDone = true;
  void moving.submit(async () => {
    const result = await boardMove(props.link.accountId, props.link.boardId, request.value);
    walked.value = [...walked.value, ...result.steps];
    props.onMoved(result.card);
    if (result.card) card.value = result.card;
    if (!result.stop) return emit("close");
    stop.value = result.stop;
    // The answer was for that step only.
    if (result.steps.length) request.value.nextId = null;
    nextId.value = "";
    touched.value = false;
  });
};
</script>
<template>
  <UiDialog :title="t('boards.move.title', { card: card.key || card.title })" :description="t('boards.move.now', { status: card.status.name })" @close="emit('close')">
    <form id="board-move-form" class="flex flex-col gap-3" novalidate @submit.prevent="go">
      <p v-if="walked.length" class="text-muted">{{ t("boards.move.path", { path: pathOf(props.card.status.name, walked) }) }}</p>
      <template v-if="stop.type === 'choose'">
        <p v-if="!stop.options.length">{{ t("boards.move.chooseNone") }}</p>
        <fieldset v-else>
          <legend class="mb-2">{{ t("boards.move.choose", { column }) }}</legend>
          <label v-for="o in stop.options" :key="o.id" class="flex items-center gap-2 rounded-sm px-1.5 py-1 hover:bg-hover"><input v-model="nextId" type="radio" name="next" class="accent-(--accent)" :value="o.id" /><span>{{ o.name }}</span><span v-if="o.name !== o.to.name" class="text-muted">→ {{ o.to.name }}</span></label>
        </fieldset>
      </template>
      <template v-else-if="stop.type === 'fields'">
        <p>{{ t("boards.move.fields", { step: stop.transition.to.name }) }}</p>
        <CardFields v-model="request.fields" :fields="stop.transition.fields.filter((f) => f.required)" :account-id="link.accountId" :board-id="link.boardId" :touched="touched" />
      </template>
      <p v-else-if="stop.type === 'confirmDone'">{{ t("boards.move.done", { column, status: stop.status.name }) }}</p>
      <template v-else>
        <p>{{ t("boards.move.failed") }}</p>
        <UiError :error="stop.error" inline />
      </template>
      <UiError v-if="moving.error.value" :error="moving.error.value" inline />
    </form>
    <template #footer>
      <button type="button" class="btn" @click="emit('close')">{{ t("boards.move.stay") }}</button>
      <button v-if="stop.type !== 'choose' || stop.options.length" type="submit" form="board-move-form" class="btn btn-primary" :disabled="moving.busy.value || (stop.type === 'choose' && !nextId)"><UiSpinner v-if="moving.busy.value" />{{ t(stop.type === "failed" ? "common.retry" : stop.type === "confirmDone" ? "boards.move.passDone" : "boards.move.go") }}</button>
    </template>
  </UiDialog>
</template>

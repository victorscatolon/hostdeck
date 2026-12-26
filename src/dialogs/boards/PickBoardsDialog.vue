<script setup lang="ts">
import { computed, onBeforeUnmount, ref, shallowRef } from "vue";
import { useI18n } from "vue-i18n";
import UiCheck from "@/components/ui/UiCheck.vue";
import UiDialog from "@/components/ui/UiDialog.vue";
import UiError from "@/components/ui/UiError.vue";
import UiSearch from "@/components/ui/UiSearch.vue";
import UiSpinner from "@/components/ui/UiSpinner.vue";
import type { BoardInfo } from "@/ipc/bindings/BoardInfo";
import { boardList, opCancel } from "@/ipc/commands";
import { newLink, openBoard } from "@/lib/boards/accounts";
import { newId } from "@/lib/layout";
import { useSubmit } from "@/lib/use-form";
import { useEntities } from "@/stores/entities";
import type { DialogMap } from "@/stores/ui";

const props = defineProps<DialogMap["boardPick"]>();
const emit = defineEmits<{ close: [] }>();
const { t } = useI18n();
const entities = useEntities();
const reading = useSubmit();
const saving = useSubmit();
const account = computed(() => entities.lists.boardAccount.find((a) => a.id === props.accountId));
const mine = entities.lists.boardLink.filter((l) => l.accountId === props.accountId);
const found = shallowRef<BoardInfo[] | null>(null);
const picked = ref(new Set(mine.map((l) => l.boardId)));
const text = ref("");
const shown = computed(() => {
  const words = text.value.toLowerCase().split(/\s+/).filter(Boolean);
  return (found.value ?? []).filter((b) => words.every((w) => `${b.name} ${b.place}`.toLowerCase().includes(w)));
});
const opId = newId();
const load = () => void reading.submit(async () => void (found.value = await boardList(props.accountId, opId)));
load();
onBeforeUnmount(() => reading.busy.value && void opCancel(opId).catch(() => undefined));
function pick(id: string, on: boolean) {
  if (on) picked.value.add(id);
  else picked.value.delete(id);
}
const save = () =>
  void saving.submit(async () => {
    const added: string[] = [];
    for (const b of found.value ?? []) {
      const link = mine.find((l) => l.boardId === b.id);
      if (picked.value.has(b.id) && !link) added.push((await entities.save("boardLink", newLink(props.accountId, b.id, b.name))).id);
      else if (!picked.value.has(b.id) && link) await entities.remove("boardLink", link.id);
    }
    emit("close");
    if (added.length === 1) openBoard(added[0]);
  });
</script>
<template>
  <UiDialog :title="t('boards.pick.title', { name: account?.name ?? '' })" :description="t('boards.pick.body')" @close="emit('close')">
    <p v-if="reading.busy.value" role="status" class="flex items-center gap-2 py-6 text-muted"><UiSpinner />{{ t("common.loading") }}</p>
    <UiError v-else-if="reading.error.value" :error="reading.error.value" inline @retry="load" />
    <template v-else-if="found">
      <p v-if="!found.length" class="py-6 text-muted">{{ t("boards.pick.none") }}</p>
      <template v-else>
        <div class="mb-2 flex"><UiSearch v-model="text" :label="t('boards.pick.search')" /></div>
        <p v-if="!shown.length" class="py-4 text-muted">{{ t("boards.pick.noMatch") }}</p>
        <ul class="flex flex-col">
          <li v-for="b in shown" :key="b.id" class="rounded-sm px-1.5 py-1 hover:bg-hover">
            <UiCheck class="w-full" :model-value="picked.has(b.id)" @update:model-value="pick(b.id, $event === true)"><span class="block truncate">{{ b.name }}</span><span v-if="b.place" class="block truncate text-xs text-muted">{{ b.place }}</span></UiCheck>
          </li>
        </ul>
      </template>
      <UiError v-if="saving.error.value" class="mt-3" :error="saving.error.value" inline />
    </template>
    <template #footer>
      <button type="button" class="btn" @click="emit('close')">{{ t("common.cancel") }}</button>
      <button type="button" class="btn btn-primary" :disabled="!found?.length || saving.busy.value" @click="save">{{ t("common.save") }}</button>
    </template>
  </UiDialog>
</template>

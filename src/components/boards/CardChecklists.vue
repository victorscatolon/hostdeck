<script setup lang="ts">
import { Plus, X } from "@lucide/vue";
import { ref, shallowReactive } from "vue";
import { useI18n } from "vue-i18n";
import IconButton from "@/components/ui/IconButton.vue";
import UiCheck from "@/components/ui/UiCheck.vue";
import type { Checklist } from "@/ipc/bindings/Checklist";
import type { ChecklistChange } from "@/ipc/bindings/ChecklistChange";
import { boardChecklist } from "@/ipc/commands";
import { useUi } from "@/stores/ui";

const lists = defineModel<Checklist[]>({ required: true });
const props = defineProps<{ accountId: string; cardId: string }>();
const { t } = useI18n();
const ui = useUi();
/** One change at a time: each answer brings all the lists. */
const busy = ref(false);
const texts = shallowReactive<Record<string, string>>({});
const doneOf = (list: Checklist) => list.items.filter((i) => i.done).length;

async function change(what: ChecklistChange) {
  if (busy.value) return false;
  busy.value = true;
  try {
    lists.value = await boardChecklist(props.accountId, props.cardId, what);
    return true;
  } catch (e) {
    ui.fail(e);
    return false;
  } finally {
    busy.value = false;
  }
}
async function create() {
  const name = (await ui.prompt({ title: t("boards.card.checklistNew"), label: t("common.name") }))?.trim();
  if (name) await change({ type: "create", name });
}
async function add(checklistId: string) {
  const name = texts[checklistId]?.trim();
  if (name && (await change({ type: "add", checklistId, name }))) texts[checklistId] = "";
}
</script>
<template>
  <section class="mt-5" :aria-label="t('boards.card.checklist')">
    <header class="mb-1 flex items-center gap-1"><h3 class="font-semibold">{{ t("boards.card.checklist") }}</h3><IconButton :icon="Plus" :size="13" :disabled="busy" :label="t('boards.card.checklistNew')" @click="create" /></header>
    <section v-for="list in lists" :key="list.id" class="mb-3" :aria-label="list.name">
      <h4 class="mb-1 flex items-center gap-2 font-medium"><span class="min-w-0 truncate">{{ list.name }}</span><span class="text-xs font-normal tabular-nums text-muted">{{ doneOf(list) }}/{{ list.items.length }}</span></h4>
      <ul>
        <li v-for="item in list.items" :key="item.id" class="group flex items-start gap-1">
          <UiCheck class="flex-1 items-start! py-1" :model-value="item.done" :disabled="busy" @update:model-value="change({ type: 'check', itemId: item.id, done: $event === true })"><span class="[overflow-wrap:anywhere]" :class="item.done && 'text-muted line-through'">{{ item.name }}</span></UiCheck>
          <IconButton class="opacity-0 focus-visible:opacity-100 group-hover:opacity-100" :icon="X" :size="13" :disabled="busy" :label="t('boards.pickList.remove', { name: item.name })" @click="change({ type: 'remove', checklistId: list.id, itemId: item.id })" />
        </li>
      </ul>
      <form class="mt-1 flex gap-2" @submit.prevent="add(list.id)"><input v-model="texts[list.id]" type="text" class="field" autocomplete="off" :readonly="busy" :aria-label="t('boards.card.checklistAdd', { name: list.name })" :placeholder="t('boards.card.checklistItem')" @keydown.esc.stop /><button type="submit" class="btn" :disabled="busy || !texts[list.id]?.trim()">{{ t("common.add") }}</button></form>
    </section>
  </section>
</template>

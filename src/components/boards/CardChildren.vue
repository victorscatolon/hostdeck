<script setup lang="ts">
import { CircleCheck, CircleDashed } from "@lucide/vue";
import { ref } from "vue";
import { useI18n } from "vue-i18n";
import UiError from "@/components/ui/UiError.vue";
import type { CardChild } from "@/ipc/bindings/CardChild";
import { boardChildAdd } from "@/ipc/commands";
import { useSubmit } from "@/lib/use-form";

const children = defineModel<CardChild[]>({ required: true });
const props = defineProps<{ accountId: string; boardId: string; cardId: string }>();
const emit = defineEmits<{ open: [child: CardChild] }>();
const { t } = useI18n();
const { busy, error, submit } = useSubmit();
const title = ref("");
const add = () => {
  if (!title.value.trim()) return;
  void submit(async () => {
    const child = await boardChildAdd(props.accountId, props.boardId, props.cardId, title.value);
    children.value = [...children.value, child];
    title.value = "";
  });
};
</script>
<template>
  <section class="mt-5" :aria-label="t('boards.card.children')">
    <h3 class="mb-1 flex items-center gap-2 font-semibold">{{ t("boards.card.children") }}<span v-if="children.length" class="text-xs font-normal tabular-nums text-muted">{{ children.filter((c) => c.status.category === "done").length }}/{{ children.length }}</span></h3>
    <ul>
      <li v-for="c in children" :key="c.id">
        <button type="button" class="menu-item w-full hover:bg-hover" @click="emit('open', c)">
          <component :is="c.status.category === 'done' ? CircleCheck : CircleDashed" :size="14" class="shrink-0" :class="c.status.category === 'done' ? 'text-ok' : 'text-muted'" aria-hidden="true" />
          <span class="shrink-0 font-mono text-xs text-muted">{{ c.key }}</span><span class="min-w-0 flex-1 truncate text-left">{{ c.title }}</span><span class="shrink-0 text-xs text-muted">{{ c.status.name }}</span>
        </button>
      </li>
    </ul>
    <form class="mt-1 flex gap-2" @submit.prevent="add"><input v-model="title" type="text" class="field" autocomplete="off" :readonly="busy" :aria-label="t('boards.card.childNew')" :placeholder="t('boards.card.childNew')" @keydown.esc.stop /><button type="submit" class="btn" :disabled="busy || !title.trim()">{{ t("common.add") }}</button></form>
    <UiError v-if="error" class="mt-2" :error="error" inline />
  </section>
</template>

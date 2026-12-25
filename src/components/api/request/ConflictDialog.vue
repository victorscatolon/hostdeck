<script setup lang="ts">
import { computed } from "vue";
import { useI18n } from "vue-i18n";
import UiDialog from "@/components/ui/UiDialog.vue";
import type { ApiRequest } from "@/ipc/bindings/ApiRequest";
import { changedFields, fieldText } from "@/lib/api/equal";
import { diffRows } from "@/lib/notes/diff-rows";

const props = defineProps<{ mine: ApiRequest; other: ApiRequest; busy: boolean }>();
const emit = defineEmits<{ close: []; mine: []; other: [] }>();
const { t } = useI18n();
const fields = computed(() => changedFields(props.other, props.mine).map((field) => ({ field, rows: diffRows(fieldText(props.other, field), fieldText(props.mine, field), 2) })));
</script>
<template>
  <UiDialog :title="t('api.pane.conflict.title')" :description="t('api.pane.conflict.body')" :width="860" @close="emit('close')">
    <div class="grid grid-cols-2 border-b border-line pb-1 text-xs font-semibold text-muted"><span>{{ t("api.pane.conflict.other") }}</span><span class="pl-2">{{ t("api.pane.conflict.mine") }}</span></div>
    <section v-for="f in fields" :key="f.field" class="border-b border-line py-2">
      <h3 class="mb-1 text-xs font-semibold">{{ t(`api.pane.conflict.field.${f.field}`) }}</h3>
      <div class="grid grid-cols-2 font-mono text-xs leading-relaxed">
        <template v-for="(r, i) in f.rows" :key="i">
          <p v-if="r.kind === 'skip'" class="col-span-2 py-0.5 text-center font-sans text-faint">{{ t("api.pane.conflict.equal", { n: r.count }, r.count) }}</p>
          <template v-else>
            <span class="selectable min-h-[1.6em] whitespace-pre-wrap px-1 [overflow-wrap:anywhere]" :class="r.kind === 'change' && r.old && 'bg-danger-soft'">{{ r.old?.text }}</span>
            <span class="selectable min-h-[1.6em] whitespace-pre-wrap border-l border-line px-2 [overflow-wrap:anywhere]" :class="r.kind === 'change' && r.now && 'bg-accent-soft'">{{ r.now?.text }}</span>
          </template>
        </template>
      </div>
    </section>
    <template #footer>
      <button type="button" class="btn mr-auto" @click="emit('close')">{{ t("api.pane.conflict.later") }}</button>
      <button type="button" class="btn" :disabled="busy" @click="emit('other')">{{ t("api.pane.conflict.useOther") }}</button>
      <button type="button" class="btn btn-primary" :disabled="busy" @click="emit('mine')">{{ t("api.pane.conflict.useMine") }}</button>
    </template>
  </UiDialog>
</template>

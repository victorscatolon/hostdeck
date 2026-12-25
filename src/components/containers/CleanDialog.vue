<script setup lang="ts">
/** Shows exactly what will be removed, and removes only that: a list made when it opened, not a rule applied later. */
import { TriangleAlert } from "@lucide/vue";
import { computed, ref } from "vue";
import { useI18n } from "vue-i18n";
import UiCheck from "@/components/ui/UiCheck.vue";
import UiDialog from "@/components/ui/UiDialog.vue";
import UiEmpty from "@/components/ui/UiEmpty.vue";
import type { ContainerResourceKind } from "@/ipc/bindings/ContainerResourceKind";
import { resourceName } from "@/lib/containers/actions";
import { totalSize, type ResourceRow } from "@/lib/containers/resources";
import { formatBytes, formatDate } from "@/lib/format";

/** `production` is the name of the host, when it is one. */
const props = defineProps<{ kind: ContainerResourceKind; rows: ResourceRow[]; production: string | null }>();
const emit = defineEmits<{ close: []; remove: [rows: ResourceRow[]] }>();
const { t } = useI18n();
const { rows } = props;
/** Volumes have data that exists nowhere else, so each one is a choice. */
const picked = ref(new Set(props.kind === "volume" ? [] : rows.map((r) => r.id)));
const chosen = computed(() => rows.filter((r) => picked.value.has(r.id)));
const all = computed({
  get: () => (chosen.value.length === 0 ? false : chosen.value.length === rows.length ? true : ("indeterminate" as const)),
  set: (on) => (picked.value = new Set(on ? rows.map((r) => r.id) : [])),
});
function pick(id: string, on: unknown) {
  if (on) picked.value.add(id);
  else picked.value.delete(id);
}
const side = (r: ResourceRow) => (r.size !== null ? formatBytes(r.size) : [r.project, formatDate(r.createdAt)].filter(Boolean).join(" · "));
function submit() {
  emit("remove", chosen.value);
  emit("close");
}
</script>
<template>
  <UiDialog :title="t(`containers.resource.${kind}.clean`)" :description="[production && t('containers.confirm.production', { name: production }), t('containers.cleanDialog.body')].filter(Boolean).join(' ')" :tone="production ? 'prod' : undefined" :width="560" @close="emit('close')">
    <UiEmpty v-if="!rows.length" small :title="t('containers.cleanDialog.nothing')" :body="t('containers.cleanDialog.nothingBody')" />
    <template v-else>
      <p v-if="kind === 'volume'" class="mb-3 flex items-start gap-2 rounded-md bg-danger-soft px-3 py-2"><TriangleAlert :size="14" class="mt-0.5 shrink-0 text-danger" aria-hidden="true" />{{ t("containers.volumeWarning") }}</p>
      <div class="overflow-hidden rounded-md border border-line">
        <div class="flex h-8 items-center gap-3 border-b border-line bg-panel px-2.5 text-xs text-muted">
          <UiCheck v-model="all" class="flex-1" :label="t('containers.cleanDialog.all')" />
          <span class="tabular-nums" role="status">{{ kind === "image" ? t("containers.cleanDialog.sum", { n: chosen.length, size: formatBytes(totalSize(chosen)) }) : t("containers.cleanDialog.selected", { n: chosen.length }) }}</span>
        </div>
        <ul class="max-h-[42vh] overflow-y-auto">
          <li v-for="r in rows" :key="r.id" class="flex min-h-7 items-center gap-3 border-b border-line px-2.5 last:border-0">
            <UiCheck class="min-w-0 flex-1" :model-value="picked.has(r.id)" @update:model-value="pick(r.id, $event)"><span class="block py-1 [overflow-wrap:anywhere]">{{ resourceName(r) }}</span></UiCheck>
            <span class="shrink-0 text-xs tabular-nums text-muted">{{ side(r) }}</span>
          </li>
        </ul>
      </div>
      <p v-if="kind === 'image'" class="mt-2 text-xs text-faint">{{ t("containers.cleanDialog.shared") }}</p>
    </template>
    <template #footer>
      <button type="button" class="btn" autofocus @click="emit('close')">{{ t("common.cancel") }}</button>
      <button v-if="rows.length" type="button" class="btn btn-danger" :disabled="!chosen.length" @click="submit">{{ t("containers.cleanDialog.submit", { n: chosen.length }) }}</button>
    </template>
  </UiDialog>
</template>

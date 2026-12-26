<script setup lang="ts">
import { Lock, Trash2 } from "@lucide/vue";
import { computed, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import IconButton from "@/components/ui/IconButton.vue";
import UiCheck from "@/components/ui/UiCheck.vue";
import UiSpinner from "@/components/ui/UiSpinner.vue";
import type { ContainerResourceKind } from "@/ipc/bindings/ContainerResourceKind";
import { resourceName } from "@/lib/containers/actions";
import { removable, type ResourceRow } from "@/lib/containers/resources";
import { formatBytes, formatDate } from "@/lib/format";

const props = defineProps<{ kind: ContainerResourceKind; rows: ResourceRow[]; removing: ReadonlySet<string>; disabled: boolean }>();
const emit = defineEmits<{ remove: [rows: ResourceRow[]] }>();
const { t } = useI18n();
const picked = ref(new Set<string>());
// What left the list, or began to be used, is no longer selected.
watch(() => props.rows, (rows) => {
  const can = new Set(rows.filter(removable).map((r) => r.id));
  picked.value = new Set([...picked.value].filter((id) => can.has(id)));
});
const free = computed(() => props.rows.filter((r) => removable(r) && !props.removing.has(r.id)));
const chosen = computed(() => free.value.filter((r) => picked.value.has(r.id)));
const all = computed({
  get: () => (chosen.value.length === 0 ? false : chosen.value.length === free.value.length ? true : ("indeterminate" as const)),
  set: (on) => (picked.value = new Set(on ? free.value.map((r) => r.id) : [])),
});
function pick(id: string, on: unknown) {
  const next = new Set(picked.value);
  if (on) next.add(id);
  else next.delete(id);
  picked.value = next;
}
const why = (r: ResourceRow) => (r.builtIn ? t("containers.cannotRemove.builtIn") : r.inUse ? t("containers.cannotRemove.inUse") : undefined);
const more = (r: ResourceRow) => (props.kind === "image" && r.detail ? t("containers.moreNames", { n: r.detail.split(", ").length }) : "");
</script>
<template>
  <div class="r-list h-full overflow-y-auto">
    <div class="r-row sticky top-0 z-10 h-8 border-b border-line bg-bg pl-4 pr-2 text-xs font-medium text-muted" :data-kind="kind">
      <UiCheck v-model="all" :aria-label="t('containers.selectAll')" :disabled="!free.length || disabled" />
      <span class="flex items-center gap-3">{{ t("containers.column.name") }}<button v-if="chosen.length" type="button" class="btn btn-danger h-6! text-xs" :disabled="disabled" @click="emit('remove', chosen)"><Trash2 :size="12" aria-hidden="true" />{{ t("containers.removeSelected", { n: chosen.length }) }}</button></span>
      <span class="r-use">{{ t("containers.column.use") }}</span>
      <span class="r-detail">{{ t(kind === "image" ? "containers.column.size" : "containers.column.driver") }}</span>
      <span class="r-project">{{ t("containers.column.project") }}</span>
      <span class="r-date">{{ t("containers.column.created") }}</span>
      <span />
    </div>
    <ul>
      <li v-for="r in rows" :key="r.id" class="r-row h-7 touch:h-11 border-b border-line pl-4 pr-2 hover:bg-hover" :data-kind="kind" :aria-busy="removing.has(r.id)">
        <UiCheck :model-value="picked.has(r.id) && removable(r)" :aria-label="t('containers.select', { name: resourceName(r) })" :disabled="!removable(r) || disabled || removing.has(r.id)" @update:model-value="pick(r.id, $event)" />
        <span class="flex min-w-0 items-center gap-2" :title="[resourceName(r), kind === 'image' && r.detail].filter(Boolean).join('\n')"><span class="selectable truncate" :class="r.name ? 'font-medium' : 'text-muted'">{{ resourceName(r) }}</span><span v-if="more(r)" class="shrink-0 text-xs text-faint">{{ more(r) }}</span></span>
        <span class="r-use truncate" :class="r.inUse || r.builtIn ? 'text-text' : 'text-faint'">{{ t(r.builtIn ? "containers.builtIn" : r.inUse ? "containers.inUse" : "containers.unused") }}</span>
        <span class="r-detail truncate text-muted" :class="kind === 'image' && 'tabular-nums'">{{ kind === "image" ? formatBytes(r.size ?? 0) : r.detail }}</span>
        <span class="r-project truncate text-muted">{{ r.project }}</span>
        <span class="r-date truncate tabular-nums text-muted">{{ formatDate(r.createdAt) }}</span>
        <span class="flex justify-end">
          <UiSpinner v-if="removing.has(r.id)" class="m-1.5" :size="12" />
          <span v-else-if="!removable(r)" class="grid size-6 place-items-center text-faint" :title="why(r)"><Lock :size="12" aria-hidden="true" /><span class="sr-only">{{ why(r) }}</span></span>
          <IconButton v-else class="size-6!" :icon="Trash2" :size="13" :label="t('containers.named.remove', { name: resourceName(r) })" :disabled="disabled" @click="emit('remove', [r])" />
        </span>
      </li>
    </ul>
  </div>
</template>
<style>
.r-list {
  container-type: inline-size;
}
/* Images have no project, and networks have no date. */
.r-row {
  display: grid;
  align-items: center;
  column-gap: 12px;
  grid-template-columns: 16px minmax(0, 1fr) 84px 24px;
}
.r-row.r-row > :is(.r-detail, .r-project, .r-date) {
  display: none;
}
@container (min-width: 480px) {
  .r-row {
    grid-template-columns: 16px minmax(0, 1fr) 84px 84px 24px;
  }
  .r-row.r-row > .r-detail {
    display: block;
  }
}
@container (min-width: 760px) {
  .r-row {
    grid-template-columns: 16px minmax(0, 1fr) 84px 84px 150px 150px 24px;
  }
  .r-row[data-kind="image"],
  .r-row[data-kind="network"] {
    grid-template-columns: 16px minmax(0, 1fr) 84px 84px 150px 24px;
  }
  .r-row:not([data-kind="image"]) > .r-project,
  .r-row:not([data-kind="network"]) > .r-date {
    display: block;
  }
}
</style>

<script setup lang="ts">
import { ChevronRight } from "@lucide/vue";
import { computed, provide, ref } from "vue";
import { useI18n } from "vue-i18n";
import UiDialog from "@/components/ui/UiDialog.vue";
import ApiImportDialog from "@/dialogs/api/ImportDialog.vue";
import ImportDialog from "@/dialogs/ImportDialog.vue";
import ObsidianImportDialog from "@/dialogs/notes/ObsidianImportDialog.vue";
import SshImportDialog from "@/dialogs/SshImportDialog.vue";
import { DIALOG_STEP } from "@/lib/dialog-step";
import { importGroups, type ImportArea, type ImportId } from "@/lib/import-sources";
import { importDashboard } from "@/lib/observe/dashboards";
import { useUi } from "@/stores/ui";
const props = defineProps<{ areas?: ImportArea[] }>();
const emit = defineEmits<{ close: [] }>();
const { t } = useI18n();
const groups = computed(() => importGroups(props.areas));
const step = ref<Exclude<ImportId, "dashboardFile"> | null>(null);
/** Where the focus returns to when going back. */
const last = ref<ImportId | null>(null);
const moved = ref(false);
const back = computed(() => (step.value ? () => (step.value = null) : null));
provide(DIALOG_STEP, { back, moved });

async function choose(id: ImportId) {
  last.value = id;
  if (id !== "dashboardFile") {
    moved.value = true;
    step.value = id;
    return;
  }
  // Its only step is choosing the file; giving up returns to the list.
  if (await importDashboard().catch(useUi().fail)) emit("close");
}
const first = computed(() => last.value ?? groups.value[0]?.sources[0]?.id);
</script>
<template>
  <SshImportDialog v-if="step === 'sshConfig'" @close="emit('close')" />
  <ApiImportDialog v-else-if="step === 'apiFiles'" @close="emit('close')" />
  <ObsidianImportDialog v-else-if="step === 'obsidian'" @close="emit('close')" />
  <ImportDialog v-else-if="step" :source="step" @close="emit('close')" />
  <UiDialog v-else :title="t('import.action')" :description="t('import.from')" :width="560" @close="emit('close')">
    <section v-for="g in groups" :key="g.area" class="mb-4 last:mb-0" :aria-label="t(`import.area.${g.area}`)">
      <h3 v-if="groups.length > 1" class="mb-1.5 text-xs font-semibold text-muted">{{ t(`import.area.${g.area}`) }}</h3>
      <ul class="overflow-hidden rounded-md border border-line">
        <li v-for="s in g.sources" :key="s.id" class="border-b border-line last:border-0">
          <button type="button" class="flex w-full items-center gap-3 px-3 py-2.5 text-left hover:bg-hover focus-visible:-outline-offset-2" :autofocus="s.id === first" @click="choose(s.id)">
            <component :is="s.icon" :size="18" :stroke-width="1.5" class="shrink-0 text-muted" aria-hidden="true" />
            <span class="min-w-0 flex-1"><span class="block font-semibold">{{ t(`import.${s.id}.name`) }}</span><span class="block text-xs text-muted">{{ t(`import.${s.id}.hint`) }}</span></span>
            <ChevronRight :size="15" class="shrink-0 text-faint" aria-hidden="true" />
          </button>
        </li>
      </ul>
    </section>
  </UiDialog>
</template>

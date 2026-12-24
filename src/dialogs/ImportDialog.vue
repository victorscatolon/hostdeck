<script setup lang="ts">
import { open } from "@tauri-apps/plugin-dialog";
import { computed, onMounted, ref } from "vue";
import { useI18n } from "vue-i18n";
import UiCheck from "@/components/ui/UiCheck.vue";
import UiDialog from "@/components/ui/UiDialog.vue";
import UiEmpty from "@/components/ui/UiEmpty.vue";
import UiError from "@/components/ui/UiError.vue";
import UiSpinner from "@/components/ui/UiSpinner.vue";
import type { ImportEntry } from "@/ipc/bindings/ImportEntry";
import type { ImportPreview } from "@/ipc/bindings/ImportPreview";
import type { ImportSource } from "@/ipc/bindings/ImportSource";
import { importPreview, importRun } from "@/ipc/commands";
import { isCode } from "@/lib/errors";
import { useSubmit } from "@/lib/use-form";
import { useEntities } from "@/stores/entities";
import { useUi } from "@/stores/ui";
const props = defineProps<{ source: ImportSource }>();
const emit = defineEmits<{ close: [] }>();
const { t } = useI18n();
const { busy, error, submit } = useSubmit();
const path = ref<string | null>(null);
const preview = ref<ImportPreview | null>(null);
/** Nothing in the default location: the file has to be chosen. */
const missing = ref(false);
const chosen = ref(new Set<string>());
const available = computed(() => preview.value?.entries.filter((e) => !e.unsupported) ?? []);
const name = computed(() => t(`import.${props.source}.name`));
const load = () =>
  submit(async () => {
    preview.value = null;
    missing.value = false;
    try {
      preview.value = await importPreview(props.source, path.value);
    } catch (e) {
      if (path.value || !isCode(e, "notFound")) throw e;
      missing.value = true;
    }
    // Those already registered start unticked, to avoid duplicates.
    chosen.value = new Set(available.value.filter((e) => !e.exists).map((e) => e.id));
  });
onMounted(load);
async function pick() {
  const extension = props.source === "winscp" ? "ini" : "json";
  const file = await open({ multiple: false, filters: [{ name: name.value, extensions: [extension] }] });
  if (!file) return;
  path.value = file;
  await load();
}
const all = computed({
  get: () => (chosen.value.size === 0 ? false : chosen.value.size === available.value.length ? true : ("indeterminate" as const)),
  set: (v) => (chosen.value = new Set(v ? available.value.map((e) => e.id) : [])),
});
function toggle(id: string, on: boolean) {
  const next = new Set(chosen.value);
  if (on) next.add(id);
  else next.delete(id);
  chosen.value = next;
}
const label = (e: ImportEntry) => (e.folder ? `${e.folder} / ${e.name}` : e.name);
const run = () =>
  submit(async () => {
    try {
      const made = await importRun(props.source, path.value, [...chosen.value]);
      const parts = [
        made.hosts ? t("import.hosts", { n: made.hosts }, made.hosts) : "",
        made.databases ? t("import.databases", { n: made.databases }, made.databases) : "",
      ];
      useUi().ok(t("import.done", { list: parts.filter(Boolean).join(", ") }));
      emit("close");
    } finally {
      // On a failure halfway, what already went in must show up.
      await useEntities().reloadKinds(["group", "host", "dbConnection"]);
    }
  });
</script>
<template>
  <UiDialog :title="t('import.title', { name })" :description="t(`import.${source}.body`)" :width="680" @close="emit('close')">
    <div class="mb-3 flex items-center gap-2">
      <span class="min-w-0 flex-1 truncate font-mono text-xs text-muted" :title="preview?.path">{{ preview?.path ?? path }}</span>
      <button type="button" class="btn" :disabled="busy" @click="pick">{{ t("import.pick") }}</button>
    </div>
    <UiError v-if="error" :error="error" inline />
    <UiEmpty v-if="missing" small :title="t('import.missing', { name })" :body="t(`import.${source}.missing`)" />
    <p v-else-if="!preview && !error" class="flex items-center gap-2 py-6 text-muted"><UiSpinner />{{ t("common.loading") }}</p>
    <UiEmpty v-else-if="preview && !preview.entries.length" small :title="t('import.empty')" />
    <template v-else-if="preview">
      <UiCheck v-model="all" class="mb-1.5" :label="t('import.selected', { n: chosen.size, total: available.length })" />
      <ul class="max-h-[46vh] overflow-y-auto rounded-md border border-line">
        <li v-for="e in preview.entries" :key="e.id" class="flex items-start gap-2.5 border-b border-line px-2.5 py-1.5 last:border-0">
          <UiCheck class="mt-px" :model-value="chosen.has(e.id)" :disabled="!!e.unsupported" :aria-label="label(e)" @update:model-value="toggle(e.id, $event === true)" />
          <div class="min-w-0 flex-1">
            <p class="flex items-center gap-2">
              <span class="truncate"><span v-if="e.folder" class="text-muted">{{ e.folder }} / </span><span class="font-semibold">{{ e.name }}</span></span>
              <span v-if="e.exists" class="shrink-0 text-xs text-muted">{{ t("import.exists") }}</span>
            </p>
            <p class="truncate font-mono text-xs text-muted">{{ e.target }}</p>
            <p v-if="e.unsupported" class="text-xs text-muted">{{ t("import.unsupported", { kind: e.unsupported }) }}</p>
            <p v-if="e.via.length" class="text-xs text-muted">{{ t("import.via", { hosts: e.via.join(" > ") }) }}</p>
            <p v-if="e.password === 'unreadable' && !e.unsupported" class="text-xs text-muted">{{ t("import.unreadable") }}</p>
            <p v-if="e.ignored.length" class="text-xs text-faint">{{ t("import.ignored", { list: e.ignored.join(", ") }) }}</p>
          </div>
        </li>
      </ul>
    </template>
    <template #footer>
      <button type="button" class="btn" @click="emit('close')">{{ t("common.cancel") }}</button>
      <button type="button" class="btn btn-primary" :disabled="busy || !chosen.size" @click="run">{{ t("import.run", { n: chosen.size }, chosen.size) }}</button>
    </template>
  </UiDialog>
</template>

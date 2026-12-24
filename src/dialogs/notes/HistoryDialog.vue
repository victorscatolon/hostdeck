<script setup lang="ts">
import { History } from "@lucide/vue";
import { onBeforeUnmount, onMounted, ref, shallowRef, watch } from "vue";
import { useI18n } from "vue-i18n";
import TextDiff from "@/components/notes/inspector/TextDiff.vue";
import UiDialog from "@/components/ui/UiDialog.vue";
import UiEmpty from "@/components/ui/UiEmpty.vue";
import UiError from "@/components/ui/UiError.vue";
import UiSpinner from "@/components/ui/UiSpinner.vue";
import type { NoteVersion } from "@/ipc/bindings/NoteVersion";
import { noteVersion, noteVersionKeep, noteVersions } from "@/ipc/commands";
import { formatBytes, formatDate } from "@/lib/format";
import { openNoteDoc } from "@/lib/notes/doc";
import { useSubmit } from "@/lib/use-form";
import { useUi } from "@/stores/ui";

const props = defineProps<{ noteId: string }>();
const emit = defineEmits<{ close: [] }>();
const { t } = useI18n();
const ui = useUi();
const { busy, error, submit } = useSubmit();
const doc = openNoteDoc(props.noteId);
onBeforeUnmount(() => doc.release());

const versions = shallowRef<NoteVersion[] | null>(null);
const chosen = ref("");
const text = ref<string | null>(null);
const VIEW = "notes.diff";
const split = ref(localStorage.getItem(VIEW) !== "unified");
watch(split, (on) => localStorage.setItem(VIEW, on ? "split" : "unified"));

onMounted(() =>
  submit(async () => {
    await doc.flush();
    versions.value = [...(await noteVersions(props.noteId))].sort((a, b) => b.at - a.at);
    chosen.value = versions.value[0]?.id ?? "";
  }),
);
watch(chosen, async (id) => {
  text.value = null;
  error.value = null;
  if (!id) return;
  try {
    const body = await noteVersion(id);
    // Another version was chosen in the meantime.
    if (chosen.value === id) text.value = body;
  } catch (e) {
    ui.fail(e);
  }
});
const restore = () =>
  submit(async () => {
    if (text.value === null) return;
    let kept: string;
    do {
      kept = doc.body.value;
      // Both sides are in conflict when it does not save and there is no error.
      if (!(await doc.flush())) throw Object.assign(new Error(), doc.error.value ?? { code: "remoteChanged" });
      // The core only keeps a version every few minutes: without this the current text would be lost.
      await noteVersionKeep(props.noteId);
    } while (doc.body.value !== kept);
    doc.set(text.value, doc);
    // If it could not be saved, the pane of the note says why.
    if (await doc.flush()) ui.ok(t("notes.shell.history.restored"));
    emit("close");
  });
function step(e: KeyboardEvent, by: number) {
  const list = versions.value ?? [];
  const next = list[list.findIndex((v) => v.id === chosen.value) + by];
  if (!next) return;
  chosen.value = next.id;
  const el = e.currentTarget as HTMLElement;
  requestAnimationFrame(() => el.querySelector<HTMLElement>('[aria-checked="true"]')?.focus());
}
</script>
<template>
  <UiDialog :title="t('notes.shell.history.title')" :description="t('notes.shell.history.body', { name: doc.meta.value?.name ?? '' })" :width="1100" @close="emit('close')">
    <UiError v-if="error" class="mb-3" :error="error" inline />
    <UiSpinner v-if="!versions && !error" />
    <UiEmpty v-else-if="versions && !versions.length" small :icon="History" :title="t('notes.shell.history.empty')" :body="t('notes.shell.history.emptyBody')" />
    <div v-else-if="versions" class="grid h-[60vh] grid-cols-[180px_minmax(0,1fr)] overflow-hidden rounded-md border border-line">
      <div role="radiogroup" :aria-label="t('notes.shell.history.versions')" class="overflow-y-auto border-r border-line bg-panel p-1" @keydown.down.prevent="step($event, 1)" @keydown.up.prevent="step($event, -1)">
        <button
          v-for="v in versions"
          :key="v.id"
          type="button"
          role="radio"
          :aria-checked="v.id === chosen"
          :tabindex="v.id === chosen ? 0 : -1"
          class="block w-full rounded-sm px-2 py-1 text-left focus-visible:-outline-offset-2"
          :class="v.id === chosen ? 'bg-accent-soft' : 'hover:bg-hover'"
          @click="chosen = v.id"
        >
          <span class="block tabular-nums">{{ formatDate(v.at) }}</span>
          <span class="block text-xs text-faint">{{ formatBytes(v.size) }}</span>
        </button>
      </div>
      <div class="min-w-0 overflow-y-auto">
        <TextDiff v-if="text !== null" :old="text" :now="doc.body.value" :split="split" :old-label="t('notes.shell.history.version')" :now-label="t('notes.shell.history.current')" />
      </div>
    </div>
    <template v-if="versions?.length" #footer>
      <div role="radiogroup" class="mr-auto flex gap-1" :aria-label="t('notes.shell.history.view')">
        <button type="button" role="radio" class="btn btn-quiet" :class="split && 'bg-accent-soft!'" :aria-checked="split" @click="split = true">{{ t("notes.shell.history.split") }}</button>
        <button type="button" role="radio" class="btn btn-quiet" :class="!split && 'bg-accent-soft!'" :aria-checked="!split" @click="split = false">{{ t("notes.shell.history.unified") }}</button>
      </div>
      <button type="button" class="btn" @click="emit('close')">{{ t("common.close") }}</button>
      <button type="button" class="btn btn-primary" :disabled="busy || text === null || text === doc.body.value" @click="restore">{{ t("notes.shell.history.restore") }}</button>
    </template>
  </UiDialog>
</template>

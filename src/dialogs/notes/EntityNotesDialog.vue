<script setup lang="ts">
import { NotebookText, Plus } from "@lucide/vue";
import { onMounted, shallowRef } from "vue";
import UiDialog from "@/components/ui/UiDialog.vue";
import UiEmpty from "@/components/ui/UiEmpty.vue";
import UiError from "@/components/ui/UiError.vue";
import UiSpinner from "@/components/ui/UiSpinner.vue";
import type { NoteMeta } from "@/ipc/bindings/NoteMeta";
import { notesForEntity } from "@/ipc/commands";
import { newNoteAbout, openNote } from "@/lib/notes/actions";
import { flushNoteDocs } from "@/lib/notes/doc";
import { useSubmit } from "@/lib/use-form";
import type { DialogMap } from "@/stores/ui";

/** Notes with a `hostdeck://` link to a host or database. */
const props = defineProps<DialogMap["entityNotes"]>();
const emit = defineEmits<{ close: [] }>();
const { error, submit } = useSubmit();
const list = shallowRef<NoteMeta[] | null>(null);
const load = () =>
  submit(async () => {
    await flushNoteDocs();
    list.value = (await notesForEntity(props.kind, props.entity.id)).filter((n) => n.trashedAt === null).sort((a, b) => b.updatedAt - a.updatedAt);
  });
onMounted(load);
/** After the dialog gives the focus back, so that the note does not lose it. */
function leave(run: () => unknown) {
  emit("close");
  setTimeout(() => void run(), 0);
}
const open = (id: string) => leave(() => openNote(id, { newTab: true }));
const create = () => leave(() => newNoteAbout(props.kind, props.entity));
</script>
<template>
  <UiDialog :title="`${$t('notes.shell.entity.title')}: ${entity.name}`" :width="460" @close="$emit('close')">
    <UiError v-if="error" :error="error" inline @retry="load" />
    <UiSpinner v-else-if="!list" />
    <UiEmpty v-else-if="!list.length" class="mx-0! px-0!" small :icon="NotebookText" :title="$t('notes.shell.entity.none')" />
    <ul v-else class="max-h-[44vh] overflow-y-auto rounded-md border border-line">
      <li v-for="n in list" :key="n.id" class="border-b border-line last:border-0">
        <button type="button" class="flex w-full items-center gap-2 px-2.5 py-1.5 text-left hover:bg-hover focus-visible:-outline-offset-2" @click="open(n.id)">
          <NotebookText :size="14" :stroke-width="1.75" class="shrink-0 text-muted" aria-hidden="true" />
          <span class="max-w-[60%] shrink-0 truncate font-medium">{{ n.name }}</span>
          <span class="min-w-0 flex-1 truncate text-xs text-muted">{{ n.path.split("/").slice(0, -1).join(" / ") }}</span>
        </button>
      </li>
    </ul>
    <template #footer>
      <button type="button" class="btn" @click="$emit('close')">{{ $t("common.close") }}</button>
      <button type="button" class="btn btn-primary" @click="create"><Plus :size="14" aria-hidden="true" />{{ $t("notes.shell.entity.new") }}</button>
    </template>
  </UiDialog>
</template>

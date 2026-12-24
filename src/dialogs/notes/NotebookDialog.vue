<script setup lang="ts">
import { computed, onMounted, reactive, shallowRef } from "vue";
import { useI18n } from "vue-i18n";
import UiColor from "@/components/ui/UiColor.vue";
import UiDialog from "@/components/ui/UiDialog.vue";
import UiError from "@/components/ui/UiError.vue";
import UiField from "@/components/ui/UiField.vue";
import UiSelect from "@/components/ui/UiSelect.vue";
import type { Notebook } from "@/ipc/bindings/Notebook";
import type { NoteProperty } from "@/ipc/bindings/NoteProperty";
import { notesProperties } from "@/ipc/commands";
import { folderPath } from "@/lib/notes/actions";
import { formatMoment } from "@/lib/notes/dates";
import { useSubmit } from "@/lib/use-form";
import { useNotes } from "@/stores/notes";
import { useUi } from "@/stores/ui";

const props = defineProps<{ value: Notebook }>();
const emit = defineEmits<{ close: [] }>();
const notes = useNotes();
const { t } = useI18n();
const { busy, error, submit } = useSubmit();
const form = reactive({ ...props.value, propertyTypes: { ...props.value.propertyTypes } });

const tree = computed(() => notes.trees.get(props.value.id));
const folders = computed(() => (tree.value?.folders ?? []).map((f) => folderPath(f.id)).sort((a, b) => a.localeCompare(b)));
const templates = computed(() => {
  const paths = (tree.value?.notes ?? []).filter((n) => n.format === "markdown" && n.trashedAt === null).map((n) => n.path);
  const inFolder = paths.filter((p) => form.templatesFolder && p.toLowerCase().startsWith(`${form.templatesFolder.toLowerCase()}/`));
  // The one in use stays in the list even if it is elsewhere or no longer exists.
  const all = new Set([...(inFolder.length ? inFolder : paths), ...(form.dailyTemplate ? [form.dailyTemplate] : [])]);
  return [{ value: "", label: t("notes.shell.notebook.noTemplate") }, ...[...all].sort((a, b) => a.localeCompare(b)).map((p) => ({ value: p, label: p }))];
});
const example = computed(() => [form.dailyFolder, formatMoment(new Date(), form.dailyFormat || "YYYY-MM-DD")].filter(Boolean).join("/"));

const KINDS = ["text", "list", "number", "checkbox", "date", "datetime", "tags"] as const;
const found = shallowRef<NoteProperty[]>([]);
onMounted(() => notesProperties(props.value.id).then((list) => (found.value = list), useUi().fail));
const kindName = (kind: string) => ((KINDS as readonly string[]).includes(kind) ? t(`notes.shell.notebook.kind.${kind}`) : kind);
const properties = computed(() => {
  const guessed = new Map(found.value.map((p) => [p.name, props.value.propertyTypes[p.name] ? null : p.kind]));
  return [...new Set([...guessed.keys(), ...Object.keys(props.value.propertyTypes)])]
    .sort((a, b) => a.localeCompare(b))
    .map((name) => ({
      name,
      options: [
        { value: "", label: t("notes.shell.notebook.automatic", { kind: kindName(guessed.get(name) ?? "text") }) },
        ...KINDS.map((k) => ({ value: k, label: kindName(k) })),
      ],
    }));
});
function setKind(name: string, kind: string) {
  const rest = Object.entries(form.propertyTypes).filter(([n]) => n !== name);
  form.propertyTypes = Object.fromEntries(kind ? [...rest, [name, kind]] : rest);
}
const folder = (text: string) => text.split("/").map((p) => p.trim()).filter(Boolean).join("/");
/** A leading `./` means the folder of the note, as in Obsidian. */
const attachments = (text: string) => (/^\.(\/|$)/.test(text.trim()) ? `./${folder(text.trim().slice(1))}` : folder(text));
const save = () =>
  form.name.trim() &&
  submit(async () => {
    // Bookmarks may have changed while the dialog was open.
    const bookmarks = notes.notebooks.find((n) => n.id === form.id)?.bookmarks ?? props.value.bookmarks;
    await notes.saveNotebook({
      ...form,
      propertyTypes: { ...form.propertyTypes },
      bookmarks,
      name: form.name.trim(),
      dailyFolder: folder(form.dailyFolder),
      dailyFormat: form.dailyFormat.trim() || "YYYY-MM-DD",
      dailyTemplate: form.dailyTemplate || null,
      templatesFolder: folder(form.templatesFolder),
      attachmentsFolder: attachments(form.attachmentsFolder),
    });
    emit("close");
  });
</script>
<template>
  <UiDialog :title="$t('notes.shell.notebook.settings')" :width="560" @close="$emit('close')">
    <form id="notebook-form" class="flex flex-col gap-5" @submit.prevent="save">
      <div class="grid grid-cols-2 gap-3">
        <UiField v-slot="{ id }" :label="$t('common.name')"><input :id="id" v-model="form.name" type="text" class="field" autocomplete="off" /></UiField>
        <UiField :label="$t('common.color')"><UiColor v-model="form.color" :label="$t('common.color')" /></UiField>
      </div>
      <section>
        <h3 class="mb-2 font-semibold">{{ $t("notes.shell.notebook.daily") }}</h3>
        <div class="grid grid-cols-2 gap-3">
          <UiField v-slot="{ id }" :label="$t('notes.shell.notebook.dailyFolder')"><input :id="id" v-model="form.dailyFolder" type="text" class="field" list="notebook-folders" autocomplete="off" /></UiField>
          <UiField v-slot="{ id }" :label="$t('notes.shell.notebook.dailyTemplate')"><UiSelect :id="id" :model-value="form.dailyTemplate ?? ''" :options="templates" @update:model-value="form.dailyTemplate = $event || null" /></UiField>
          <UiField v-slot="{ id, describedby }" class="col-span-2" :label="$t('notes.shell.notebook.dailyFormat')" :hint="$t('notes.shell.notebook.dailyFormatHint', { example })">
            <input :id="id" v-model="form.dailyFormat" type="text" class="field font-mono" autocomplete="off" spellcheck="false" placeholder="YYYY-MM-DD" :aria-describedby="describedby" />
          </UiField>
        </div>
      </section>
      <section>
        <h3 class="mb-2 font-semibold">{{ $t("notes.shell.notebook.folders") }}</h3>
        <div class="grid grid-cols-2 gap-3">
          <UiField v-slot="{ id }" :label="$t('notes.shell.notebook.templatesFolder')"><input :id="id" v-model="form.templatesFolder" type="text" class="field" list="notebook-folders" autocomplete="off" /></UiField>
          <UiField v-slot="{ id }" :label="$t('notes.shell.notebook.attachmentsFolder')"><input :id="id" v-model="form.attachmentsFolder" type="text" class="field" list="notebook-folders" autocomplete="off" /></UiField>
        </div>
        <p class="mt-1 text-xs text-faint">{{ $t("notes.shell.notebook.rootHint") }} {{ $t("notes.shell.notebook.attachmentsHint") }}</p>
        <datalist id="notebook-folders"><option v-for="f in folders" :key="f" :value="f" /></datalist>
      </section>
      <section>
        <h3 class="font-semibold">{{ $t("notes.shell.notebook.properties") }}</h3>
        <p class="mb-2 text-muted">{{ $t(properties.length ? "notes.shell.notebook.propertiesBody" : "notes.shell.notebook.noProperties") }}</p>
        <ul v-if="properties.length" class="max-h-56 overflow-y-auto border-t border-line">
          <li v-for="p in properties" :key="p.name" class="flex h-9 items-center gap-3 border-b border-line">
            <span class="min-w-0 flex-1 truncate" :title="p.name">{{ p.name }}</span>
            <span class="w-52"><UiSelect quiet :label="p.name" :model-value="form.propertyTypes[p.name] ?? ''" :options="p.options" @update:model-value="setKind(p.name, $event)" /></span>
          </li>
        </ul>
      </section>
      <UiError v-if="error" :error="error" inline />
    </form>
    <template #footer>
      <button type="button" class="btn" @click="$emit('close')">{{ $t("common.cancel") }}</button>
      <button type="submit" form="notebook-form" class="btn btn-primary" :disabled="busy || !form.name.trim()">{{ $t("common.save") }}</button>
    </template>
  </UiDialog>
</template>

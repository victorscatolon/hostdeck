<script setup lang="ts">
import { open } from "@tauri-apps/plugin-dialog";
import { computed, nextTick, onMounted, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import UiCheck from "@/components/ui/UiCheck.vue";
import UiDialog from "@/components/ui/UiDialog.vue";
import UiEmpty from "@/components/ui/UiEmpty.vue";
import UiError from "@/components/ui/UiError.vue";
import UiField from "@/components/ui/UiField.vue";
import UiSelect from "@/components/ui/UiSelect.vue";
import UiSpinner from "@/components/ui/UiSpinner.vue";
import type { ImportEntry } from "@/ipc/bindings/ImportEntry";
import type { ImportPreview } from "@/ipc/bindings/ImportPreview";
import type { ImportSource } from "@/ipc/bindings/ImportSource";
import { importPreview, importRun } from "@/ipc/commands";
import { isCode } from "@/lib/errors";
import { groupOptions } from "@/lib/options";
import { useSubmit } from "@/lib/use-form";
import { useEntities } from "@/stores/entities";
import { useUi } from "@/stores/ui";
const props = defineProps<{ source: ImportSource }>();
const emit = defineEmits<{ close: [] }>();
const i18n = useI18n();
const { t } = i18n;
/** Extensions of the file, and whether the program keeps it in a known place. A `.env` may be called `.env.local`. */
const FILES: Record<ImportSource, { extensions: string[]; installed: boolean }> = {
  winscp: { extensions: ["ini"], installed: true },
  dbeaver: { extensions: ["json"], installed: true },
  dotenv: { extensions: [], installed: false },
  bitwarden: { extensions: ["json"], installed: false },
  onepassword: { extensions: ["1pux"], installed: false },
};
const { busy, error, submit } = useSubmit();
const path = ref<string | null>(null);
const preview = ref<ImportPreview | null>(null);
/** Nothing in the default location: the file has to be chosen. */
const missing = ref(false);
const chosen = ref(new Set<string>());
/** The file asks for a password; `password` is the one typed and `opened` the one that worked. */
const locked = ref(false);
const rejected = ref(false);
const password = ref("");
const opened = ref<string | null>(null);
const passwordInput = ref<HTMLInputElement | null>(null);
/** Bitwarden export that only its own account opens. */
const restricted = ref(false);
/** Imported from a file in plain text: the reminder stays until it is read. */
const finished = ref("");
const projects = groupOptions(() => "credential");
const project = ref("");
const groupId = computed(() => (props.source === "dotenv" && project.value) || null);
const available = computed(() => preview.value?.entries.filter((e) => !e.unsupported) ?? []);
const name = computed(() => t(`import.${props.source}.name`));
const load = () =>
  submit(async () => {
    preview.value = null;
    missing.value = restricted.value = rejected.value = false;
    if (!path.value && !FILES[props.source].installed) {
      missing.value = true;
      return;
    }
    const typed = password.value || null;
    try {
      preview.value = await importPreview(props.source, path.value, typed, groupId.value);
      opened.value = typed;
      locked.value = false;
    } catch (e) {
      if (isCode(e, "wrongPassword")) {
        locked.value = true;
        rejected.value = typed !== null;
      } else if (props.source === "bitwarden" && isCode(e, "unsupported")) restricted.value = true;
      else if (!path.value && isCode(e, "notFound")) missing.value = true;
      else throw e;
      return;
    }
    // Those already registered start unticked, to avoid duplicates.
    chosen.value = new Set(available.value.filter((e) => !e.exists).map((e) => e.id));
  });
onMounted(load);
// The field is disabled while the file is read.
watch(busy, async (now) => {
  if (now || !locked.value) return;
  await nextTick();
  passwordInput.value?.select();
});
async function pick() {
  const { extensions } = FILES[props.source];
  const file = await open({ multiple: false, filters: extensions.length ? [{ name: name.value, extensions }] : [] });
  if (!file) return;
  path.value = file;
  password.value = "";
  locked.value = false;
  await load();
}
/** What already exists depends on the project; the rest of the choice is kept. */
watch(project, () =>
  submit(async () => {
    if (!preview.value) return;
    const before = new Map(preview.value.entries.map((e) => [e.id, e.exists]));
    preview.value = await importPreview(props.source, path.value, opened.value, groupId.value);
    const kept = (e: ImportEntry) => (before.get(e.id) === e.exists ? chosen.value.has(e.id) : !e.exists);
    chosen.value = new Set(available.value.filter(kept).map((e) => e.id));
  }),
);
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
/** Names of what is left out are codes in the credentials and names of the source program in the rest. */
const part = (code: string) => (i18n.te(`import.parts.${code}`) ? t(`import.parts.${code}`) : code);
const run = () =>
  submit(async () => {
    try {
      const made = await importRun(props.source, path.value, [...chosen.value], opened.value, groupId.value);
      const parts = [
        made.hosts ? t("import.hosts", { n: made.hosts }, made.hosts) : "",
        made.databases ? t("import.databases", { n: made.databases }, made.databases) : "",
        made.credentials ? t("import.credentials", { n: made.credentials }, made.credentials) : "",
      ];
      const done = t("import.done", { list: parts.filter(Boolean).join(", ") });
      if (preview.value?.plainText) finished.value = done;
      else {
        useUi().ok(done);
        emit("close");
      }
    } finally {
      // On a failure halfway, what already went in must show up.
      await useEntities().reloadKinds(["group", "host", "dbConnection", "credential"]);
    }
  });
</script>
<template>
  <UiDialog :title="t('import.title', { name })" :description="t(`import.${source}.body`)" :width="680" @close="emit('close')">
    <div v-if="!finished" class="mb-3 flex items-center gap-2">
      <span class="min-w-0 flex-1 truncate font-mono text-xs text-muted" :title="preview?.path">{{ preview?.path ?? path }}</span>
      <button type="button" class="btn" :disabled="busy" @click="pick">{{ t("import.pick") }}</button>
    </div>
    <UiError v-if="error" class="mb-3" :error="error" inline />
    <div v-if="finished" role="status">
      <p>{{ finished }}</p>
      <div class="mt-3 rounded-md border border-line px-3 py-2.5">
        <p v-if="source !== 'dotenv'" class="font-semibold">{{ t("import.plainTitle") }}</p>
        <p class="mt-0.5 text-muted">{{ t(source === "dotenv" ? "import.plainEnv" : "import.plainBody") }}</p>
      </div>
    </div>
    <UiEmpty v-else-if="missing" small :title="FILES[source].installed ? t('import.missing', { name }) : t('import.choose')" :body="t(`import.${source}.missing`)" />
    <UiEmpty v-else-if="restricted" small :title="t('import.bitwarden.restricted')" :body="t('import.bitwarden.restrictedBody')" />
    <form v-else-if="locked" id="import-password" class="max-w-[360px]" @submit.prevent="password && load()">
      <UiField v-slot="{ id, invalid, describedby }" :label="t('import.password')" :hint="t('import.passwordHint', { name })" :error="rejected ? t('errors.wrongPassword.title') : null">
        <input :id="id" ref="passwordInput" v-model="password" type="password" class="field" autocomplete="off" :disabled="busy" :aria-invalid="invalid" :aria-describedby="describedby" />
      </UiField>
    </form>
    <p v-else-if="!preview && !error" class="flex items-center gap-2 py-6 text-muted"><UiSpinner />{{ t("common.loading") }}</p>
    <UiEmpty v-else-if="preview && !preview.entries.length" small :title="t('import.empty')" />
    <template v-else-if="preview">
      <UiField v-if="source === 'dotenv'" v-slot="{ id }" class="mb-3 max-w-[360px]" :label="t('import.project')">
        <UiSelect :id="id" v-model="project" :options="projects" :disabled="busy" />
      </UiField>
      <UiCheck v-model="all" class="mb-1.5" :label="t('import.selected', { n: chosen.size, total: available.length })" />
      <ul class="max-h-[46vh] overflow-y-auto rounded-md border border-line">
        <li v-for="e in preview.entries" :key="e.id" class="flex items-start gap-2.5 border-b border-line px-2.5 py-1.5 last:border-0">
          <UiCheck class="mt-px" :model-value="chosen.has(e.id)" :disabled="!!e.unsupported" :aria-label="label(e)" @update:model-value="toggle(e.id, $event === true)" />
          <div class="min-w-0 flex-1">
            <p class="flex items-center gap-2">
              <span class="truncate"><span v-if="e.folder" class="text-muted">{{ e.folder }} / </span><span class="font-semibold">{{ e.name }}</span></span>
              <span v-if="e.exists" class="shrink-0 text-xs text-muted">{{ t("import.exists") }}</span>
            </p>
            <p v-if="e.target" class="truncate font-mono text-xs text-muted">{{ e.target }}</p>
            <p v-if="e.unsupported" class="text-xs text-muted">{{ t("import.unsupported", { kind: part(e.unsupported) }) }}</p>
            <p v-if="e.via.length" class="text-xs text-muted">{{ t("import.via", { hosts: e.via.join(" > ") }) }}</p>
            <p v-if="e.password === 'unreadable' && !e.unsupported" class="text-xs text-muted">{{ t("import.unreadable") }}</p>
            <p v-if="e.ignored.length" class="text-xs text-faint">{{ t("import.ignored", { list: e.ignored.map(part).join(", ") }) }}</p>
          </div>
        </li>
      </ul>
    </template>
    <template #footer>
      <button v-if="finished" type="button" class="btn btn-primary" @click="emit('close')">{{ t("common.close") }}</button>
      <template v-else>
        <button type="button" class="btn" @click="emit('close')">{{ t("common.cancel") }}</button>
        <button v-if="locked" type="submit" form="import-password" class="btn btn-primary" :disabled="busy || !password">{{ t("import.open") }}</button>
        <button v-else type="button" class="btn btn-primary" :disabled="busy || !chosen.size || !preview" @click="run">{{ t("import.run", { n: chosen.size }, chosen.size) }}</button>
      </template>
    </template>
  </UiDialog>
</template>

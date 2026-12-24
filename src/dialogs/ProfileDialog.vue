<script setup lang="ts">
import { open } from "@tauri-apps/plugin-dialog";
import { Plus, X } from "@lucide/vue";
import { computed, onMounted, reactive } from "vue";
import { useI18n } from "vue-i18n";
import IconButton from "@/components/ui/IconButton.vue";
import UiDialog from "@/components/ui/UiDialog.vue";
import UiError from "@/components/ui/UiError.vue";
import UiField from "@/components/ui/UiField.vue";
import UiSelect from "@/components/ui/UiSelect.vue";
import type { TerminalProfile } from "@/ipc/bindings/TerminalProfile";
import { useSubmit } from "@/lib/use-form";
import { useTerminals } from "@/stores/terminals";

const props = defineProps<{ value: TerminalProfile }>();
const emit = defineEmits<{ close: [] }>();
const { t } = useI18n();
const terminals = useTerminals();
const { busy, error, submit } = useSubmit();
const form = reactive({ name: props.value.name, shell: props.value.shell, cwd: props.value.cwd ?? "", startupCommand: props.value.startupCommand ?? "" });
const env = reactive(Object.entries(props.value.env).map(([key, value]) => ({ key, value: value ?? "" })));
onMounted(() => {
  if (!terminals.shells) void submit(async () => {
    await terminals.loadShells();
  });
});
const shells = computed(() => {
  const found = (terminals.shells ?? []).map((s) => ({ value: s.id, label: s.name }));
  // Chosen on another computer: stays visible instead of changing by itself.
  const missing = form.shell && !found.some((s) => s.value === form.shell) ? [{ value: form.shell, label: t("profile.missingShell", { name: form.shell }) }] : [];
  return [{ value: "", label: t("profile.defaultShell") }, ...found, ...missing];
});
const badKey = (key: string) => key.trim() !== "" && !/^[A-Za-z_][A-Za-z0-9_]*$/.test(key.trim());
const valid = computed(() => form.name.trim() !== "" && !env.some((e) => badKey(e.key)));
async function pickFolder() {
  const dir = await open({ directory: true, title: t("profile.cwd") });
  if (dir) form.cwd = dir;
}
const save = () =>
  valid.value &&
  submit(async () => {
    await terminals.saveProfile({
      id: props.value.id,
      name: form.name.trim(),
      shell: form.shell,
      cwd: form.cwd.trim() || null,
      startupCommand: form.startupCommand.trim() || null,
      env: Object.fromEntries(env.filter((e) => e.key.trim()).map((e) => [e.key.trim(), e.value])),
    });
    emit("close");
  });
</script>
<template>
  <UiDialog :title="t(value.id ? 'profile.edit' : 'profile.new')" @close="emit('close')">
    <form id="profile-form" class="flex flex-col gap-3" @submit.prevent="save">
      <UiField v-slot="{ id }" :label="t('common.name')"><input :id="id" v-model="form.name" type="text" class="field" autocomplete="off" /></UiField>
      <UiField v-slot="{ id }" :label="t('profile.shell')"><UiSelect :id="id" v-model="form.shell" :options="shells" /></UiField>
      <UiField v-slot="{ id }" :label="t('profile.cwd')" optional>
        <div class="flex gap-2">
          <input :id="id" v-model="form.cwd" type="text" class="field font-mono text-xs" spellcheck="false" />
          <button type="button" class="btn" @click="pickFolder">{{ t("common.browse") }}</button>
        </div>
      </UiField>
      <UiField v-slot="{ id, describedby }" :label="t('profile.startup')" optional :hint="t('profile.startupHint')"><input :id="id" v-model="form.startupCommand" type="text" class="field font-mono text-xs" spellcheck="false" :aria-describedby="describedby" /></UiField>
      <fieldset class="flex flex-col gap-1.5">
        <legend class="mb-1 text-xs font-medium text-muted">{{ t("profile.env") }}</legend>
        <div v-for="(e, i) in env" :key="i" class="flex items-center gap-1.5">
          <input v-model="e.key" type="text" class="field w-2/5! font-mono text-xs" :aria-label="t('profile.envName')" :placeholder="t('profile.envName')" :aria-invalid="badKey(e.key)" spellcheck="false" />
          <input v-model="e.value" type="text" class="field font-mono text-xs" :aria-label="t('profile.envValue')" :placeholder="t('profile.envValue')" spellcheck="false" />
          <IconButton :icon="X" :size="13" :label="t('common.removeItem', { name: e.key || t('profile.envName') })" @click="env.splice(i, 1)" />
        </div>
        <p v-if="env.some((e) => badKey(e.key))" class="text-xs text-danger">{{ t("profile.envBad") }}</p>
        <button type="button" class="btn btn-quiet self-start" @click="env.push({ key: '', value: '' })"><Plus :size="13" aria-hidden="true" />{{ t("profile.envAdd") }}</button>
      </fieldset>
      <UiError v-if="error" :error="error" inline />
    </form>
    <template #footer>
      <button type="button" class="btn" @click="emit('close')">{{ t("common.cancel") }}</button>
      <button type="submit" form="profile-form" class="btn btn-primary" :disabled="busy || !valid">{{ t("common.save") }}</button>
    </template>
  </UiDialog>
</template>

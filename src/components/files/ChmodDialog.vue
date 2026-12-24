<script setup lang="ts">
import { computed, ref } from "vue";
import { useI18n } from "vue-i18n";
import UiCheck from "@/components/ui/UiCheck.vue";
import UiDialog from "@/components/ui/UiDialog.vue";
import UiError from "@/components/ui/UiError.vue";
import UiField from "@/components/ui/UiField.vue";
import type { FileEntry } from "@/ipc/bindings/FileEntry";
import type { FileSide } from "@/ipc/bindings/FileSide";
import { fileChmod } from "@/ipc/commands";
import { isDir } from "@/lib/file-list";
import { formatMode, octalMode } from "@/lib/paths";
import { useSubmit } from "@/lib/use-form";
const props = defineProps<{ side: FileSide; entries: FileEntry[] }>();
const emit = defineEmits<{ close: []; done: [] }>();
const { t } = useI18n();
const { busy, error, submit } = useSubmit();
const mode = ref(props.entries[0]?.mode ?? 0o644);
const text = ref(octalMode(mode.value));
const recursive = ref(false);
const anyDir = computed(() => props.entries.some(isDir));
const valid = computed(() => /^[0-7]{3,4}$/.test(text.value));
const rows = ["owner", "group", "others"] as const;
const cols = ["read", "write", "execute"] as const;
const bit = (r: number, c: number) => 1 << (8 - (r * 3 + c));
function set(b: number, on: boolean) {
  mode.value = on ? mode.value | b : mode.value & ~b;
  text.value = octalMode(mode.value);
}
function type(value: string) {
  text.value = value;
  if (valid.value) mode.value = Number.parseInt(value, 8);
}
const save = () =>
  valid.value &&
  submit(async () => {
    for (const e of props.entries) await fileChmod({ side: props.side, path: e.path }, mode.value, recursive.value && isDir(e));
    emit("done");
    emit("close");
  });
</script>
<template>
  <UiDialog :title="t('files.permissions')" :description="entries.length === 1 ? entries[0].path : t('files.items', { n: entries.length }, entries.length)" :width="420" @close="emit('close')">
    <form id="chmod-form" @submit.prevent="save">
      <table class="mb-4 w-full">
        <thead><tr class="text-xs text-muted"><td /><th v-for="c in cols" :key="c" scope="col" class="pb-1.5 font-medium">{{ t(`files.perm.${c}`) }}</th></tr></thead>
        <tbody>
          <tr v-for="(r, i) in rows" :key="r" class="border-t border-line">
            <th scope="row" class="py-1.5 text-left font-medium">{{ t(`files.perm.${r}`) }}</th>
            <td v-for="(c, j) in cols" :key="c" class="text-center"><UiCheck :model-value="(mode & bit(i, j)) !== 0" :aria-label="`${t(`files.perm.${r}`)}: ${t(`files.perm.${c}`)}`" @update:model-value="set(bit(i, j), $event === true)" /></td>
          </tr>
        </tbody>
      </table>
      <UiField v-slot="{ id, invalid }" :label="t('files.octal')" :error="valid ? null : t('files.octalInvalid')" :hint="formatMode(mode)">
        <input :id="id" :value="text" type="text" inputmode="numeric" maxlength="4" class="field max-w-24 font-mono" :aria-invalid="invalid" @input="type(($event.target as HTMLInputElement).value)" />
      </UiField>
      <UiCheck v-if="anyDir" v-model="recursive" class="mt-3" :label="t('files.recursive')" />
      <UiError v-if="error" class="mt-3" :error="error" inline />
    </form>
    <template #footer>
      <button type="button" class="btn" @click="emit('close')">{{ t("common.cancel") }}</button>
      <button type="submit" form="chmod-form" class="btn btn-primary" :disabled="busy || !valid">{{ t("common.apply") }}</button>
    </template>
  </UiDialog>
</template>

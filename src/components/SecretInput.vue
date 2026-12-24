<script setup lang="ts">
import { Copy, Eye, EyeOff, Pencil, Trash2 } from "@lucide/vue";
import { computed, ref } from "vue";
import { useI18n } from "vue-i18n";
import { secretCopy, secretReveal } from "@/ipc/commands";
import type { SecretDraft } from "@/lib/secrets";
import { usePrefs } from "@/stores/prefs";
import { useUi } from "@/stores/ui";
import IconButton from "./ui/IconButton.vue";

const draft = defineModel<SecretDraft>({ required: true });
defineProps<{ id?: string; multiline?: boolean; placeholder?: string }>();
const ui = useUi();
const prefs = usePrefs();
const { t } = useI18n();
const editing = ref(false);
const revealed = ref<string | null>(null);
const stored = computed(() => draft.value.id !== null && !draft.value.removed && !editing.value);

const update = (patch: Partial<SecretDraft>) => (draft.value = { ...draft.value, ...patch });
async function toggleReveal() {
  if (revealed.value !== null) revealed.value = null;
  else revealed.value = await secretReveal(draft.value.id!);
}
async function copy() {
  await secretCopy(draft.value.id!);
  const s = prefs.value.clearClipboardSeconds;
  ui.ok(t("secret.copied"), s ? t("secret.willClear", { s }) : undefined);
}
function remove() {
  revealed.value = null;
  update({ removed: true, value: "" });
}
</script>
<template>
  <div v-if="stored">
    <div class="field flex items-center gap-0.5 pr-0.5">
      <span class="flex-1 text-muted">{{ $t("secret.stored") }}</span>
      <IconButton :icon="revealed === null ? Eye : EyeOff" :size="14" :label="$t(revealed === null ? 'secret.reveal' : 'secret.hide')" @click="toggleReveal" />
      <IconButton :icon="Copy" :size="14" :label="$t('secret.copy')" @click="copy" />
      <IconButton :icon="Pencil" :size="14" :label="$t('secret.replace')" @click="((editing = true), (revealed = null))" />
      <IconButton :icon="Trash2" :size="14" :label="$t('secret.remove')" @click="remove" />
    </div>
    <pre v-if="revealed !== null" class="mt-1 max-h-32 overflow-auto whitespace-pre-wrap break-all rounded-md bg-panel px-2 py-1.5 font-mono text-xs">{{ revealed }}</pre>
  </div>
  <textarea v-else-if="multiline" :id="id" :value="draft.value" rows="4" class="field font-mono text-xs" spellcheck="false" autocomplete="off" :placeholder="placeholder" @input="update({ value: ($event.target as HTMLTextAreaElement).value })" />
  <input v-else :id="id" :value="draft.value" type="password" class="field" autocomplete="new-password" :placeholder="placeholder" @input="update({ value: ($event.target as HTMLInputElement).value })" />
</template>

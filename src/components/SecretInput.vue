<script setup lang="ts">
import { Copy, Eye, EyeOff, Pencil, Trash2 } from "@lucide/vue";
import { computed, ref } from "vue";
import { secretCopy, secretReveal } from "@/ipc/commands";
import { copiedToast } from "@/lib/credentials";
import { isCode } from "@/lib/errors";
import type { SecretDraft } from "@/lib/secrets";
import IconButton from "./ui/IconButton.vue";

const draft = defineModel<SecretDraft>({ required: true });
/** `keep`: the value goes away with its owner, not by itself. */
defineProps<{ id?: string; multiline?: boolean; rows?: number; keep?: boolean; placeholder?: string; invalid?: boolean; describedby?: string }>();
const editing = ref(false);
const revealed = ref<string | null>(null);
/** The sync does not bring secrets by default, so the value may exist only on another device. */
const missing = ref(false);
const stored = computed(() => draft.value.id !== null && !draft.value.removed && !editing.value && !draft.value.value);

const update = (patch: Partial<SecretDraft>) => (draft.value = { ...draft.value, ...patch });
async function read(action: () => Promise<void>) {
  try {
    await action();
    missing.value = false;
  } catch (e) {
    if (!isCode(e, "notFound")) throw e;
    missing.value = true;
  }
}
const toggleReveal = () => read(async () => void (revealed.value = revealed.value === null ? await secretReveal(draft.value.id!) : null));
const copy = () => read(async () => (await secretCopy(draft.value.id!), copiedToast()));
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
      <IconButton v-if="!keep" :icon="Trash2" :size="14" :label="$t('secret.remove')" @click="remove" />
    </div>
    <pre v-if="revealed !== null" class="mt-1 max-h-32 overflow-auto whitespace-pre-wrap break-all rounded-md bg-panel px-2 py-1.5 font-mono text-xs">{{ revealed }}</pre>
    <p v-if="missing" role="alert" class="mt-1 text-xs text-danger">{{ $t("secret.missing") }}. {{ $t("secret.missingBody") }}</p>
  </div>
  <textarea v-else-if="multiline" :id="id" :value="draft.value" :rows="rows ?? 4" class="field font-mono text-xs" :aria-invalid="invalid" :aria-describedby="describedby" spellcheck="false" autocomplete="off" :placeholder="placeholder" @input="update({ value: ($event.target as HTMLTextAreaElement).value })" />
  <input v-else :id="id" :value="draft.value" type="password" class="field" :aria-invalid="invalid" :aria-describedby="describedby" autocomplete="new-password" :placeholder="placeholder" @input="update({ value: ($event.target as HTMLInputElement).value })" />
</template>

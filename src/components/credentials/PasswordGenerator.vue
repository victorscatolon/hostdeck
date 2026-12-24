<script setup lang="ts">
import { RefreshCw } from "@lucide/vue";
import { computed, reactive, watch } from "vue";
import { useI18n } from "vue-i18n";
import UiCheck from "@/components/ui/UiCheck.vue";
import UiField from "@/components/ui/UiField.vue";
import type { PasswordOptions } from "@/ipc/bindings/PasswordOptions";
import { passwordGenerate } from "@/ipc/commands";
import { useEphemeral } from "@/lib/use-ephemeral";
defineEmits<{ use: [password: string] }>();
const { t } = useI18n();
// Limits of the core.
const MIN = 4;
const MAX = 256;
const SETS = ["lowercase", "uppercase", "digits", "symbols"] as const;
const options = reactive<PasswordOptions>({ length: 24, lowercase: true, uppercase: true, digits: true, symbols: true, avoidAmbiguous: false });
const { value: password, load, drop } = useEphemeral<string>(() => true);
const problem = computed(() => (!SETS.some((s) => options[s]) ? "sets" : !Number.isInteger(options.length) || options.length < MIN || options.length > MAX ? "length" : null));
async function generate() {
  if (problem.value) drop();
  else await load(() => passwordGenerate({ ...options }));
}
watch(options, generate, { immediate: true });
</script>
<template>
  <div role="group" class="mt-2 flex flex-col gap-2.5 rounded-md border border-line bg-panel p-3" :aria-label="t('generator.title')">
    <output class="selectable block min-h-7 break-all rounded-md bg-raised px-2 py-1.5 font-mono text-xs" data-test="generated">{{ password }}</output>
    <div class="flex flex-wrap items-start gap-x-5 gap-y-2.5">
      <UiField v-slot="{ id, invalid, describedby }" class="w-32" :label="t('generator.length')" :error="problem === 'length' ? t('generator.lengthInvalid', { min: MIN, max: MAX }) : null">
        <!-- Enter here would save the form. -->
        <input :id="id" v-model.number="options.length" type="number" :min="MIN" :max="MAX" class="field font-mono" :aria-invalid="invalid" :aria-describedby="describedby" @keydown.enter.prevent="generate" />
      </UiField>
      <div class="min-w-0 flex-1 basis-60">
        <div class="flex flex-wrap gap-x-4 gap-y-1.5 pt-5">
          <UiCheck v-for="s in SETS" :key="s" :model-value="options[s]" :label="t(`generator.${s}`)" @update:model-value="options[s] = $event === true" />
          <UiCheck :model-value="options.avoidAmbiguous" :label="t('generator.avoidAmbiguous')" @update:model-value="options.avoidAmbiguous = $event === true" />
        </div>
        <p v-if="problem === 'sets'" class="mt-1 text-xs text-danger" role="alert">{{ t("generator.noSets") }}</p>
      </div>
    </div>
    <div class="flex gap-2">
      <button type="button" class="btn btn-primary" :disabled="!password" @click="password && $emit('use', password)">{{ t("generator.use") }}</button>
      <button type="button" class="btn" :disabled="problem !== null" @click="generate"><RefreshCw :size="13" aria-hidden="true" />{{ t("generator.again") }}</button>
    </div>
  </div>
</template>

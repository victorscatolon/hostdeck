<script setup lang="ts">
import { computed } from "vue";
import { useI18n } from "vue-i18n";
import UiField from "@/components/ui/UiField.vue";
import UiSelect from "@/components/ui/UiSelect.vue";
import type { ApiSettings } from "@/ipc/bindings/ApiSettings";
import type { Effective } from "@/lib/api/settings";

const model = defineModel<ApiSettings>({ required: true });
const props = defineProps<{ inherited: Effective }>();
const { t } = useI18n();
const FLAGS = ["followRedirects", "keepMethod", "cookies", "encodeUrl"] as const;
const onOff = (on: boolean) => t(on ? "api.pane.settings.on" : "api.pane.settings.off");
const flagOptions = (f: (typeof FLAGS)[number]) => [{ value: "", label: t("api.pane.settings.inherit", { value: onOff(props.inherited[f]) }) }, { value: "true", label: onOff(true) }, { value: "false", label: onOff(false) }];
const VERSIONS = { auto: "", http1: "HTTP/1.1", http2: "HTTP/2" };
const version = (v: keyof typeof VERSIONS) => VERSIONS[v] || t("api.pane.settings.auto");
const versions = computed(() => [{ value: "", label: t("api.pane.settings.inherit", { value: version(props.inherited.httpVersion) }) }, ...(["auto", "http1", "http2"] as const).map((value) => ({ value, label: version(value) }))]);
const patch = (p: Partial<ApiSettings>) => (model.value = { ...model.value, ...p });
function number(e: Event, scale = 1): number | null {
  const text = (e.target as HTMLInputElement).value.trim();
  const n = Math.round(Number(text) * scale);
  return text === "" || !Number.isFinite(n) || n < 0 ? null : Math.min(n, 0xffff_ffff);
}
</script>
<template>
  <div class="@container h-full overflow-y-auto px-3 py-3">
    <div class="grid max-w-[760px] gap-x-4 gap-y-3 @[520px]:grid-cols-2">
      <UiField v-for="f in FLAGS" :key="f" v-slot="{ id }" :label="t(`api.pane.settings.${f}`)" :hint="t(`api.pane.settings.${f}Hint`)">
        <UiSelect :id="id" :model-value="model[f] === null ? '' : String(model[f])" :options="flagOptions(f)" @update:model-value="patch({ [f]: $event === '' ? null : $event === 'true' })" />
      </UiField>
      <UiField v-slot="{ id }" :label="t('api.pane.settings.maxRedirects')"><input :id="id" :value="model.maxRedirects ?? ''" type="number" min="0" class="field" :placeholder="String(inherited.maxRedirects)" @change="patch({ maxRedirects: number($event) })" /></UiField>
      <UiField v-slot="{ id }" :label="t('api.pane.settings.timeout')" :hint="t('api.pane.settings.timeoutHint')"><input :id="id" :value="model.timeoutMs === null ? '' : model.timeoutMs / 1000" type="number" min="0" step="any" class="field" :placeholder="String(inherited.timeoutMs / 1000)" @change="patch({ timeoutMs: number($event, 1000) })" /></UiField>
      <UiField v-slot="{ id }" :label="t('api.pane.settings.httpVersion')"><UiSelect :id="id" :model-value="model.httpVersion ?? ''" :options="versions" @update:model-value="patch({ httpVersion: ($event || null) as ApiSettings['httpVersion'] })" /></UiField>
    </div>
  </div>
</template>

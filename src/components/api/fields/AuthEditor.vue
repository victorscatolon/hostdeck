<script setup lang="ts">
import { ChevronRight, Copy, ExternalLink } from "@lucide/vue";
import { openUrl } from "@tauri-apps/plugin-opener";
import { computed, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import UiField from "@/components/ui/UiField.vue";
import UiSelect from "@/components/ui/UiSelect.vue";
import UiSpinner from "@/components/ui/UiSpinner.vue";
import UiSwitch from "@/components/ui/UiSwitch.vue";
import type { ApiAuth } from "@/ipc/bindings/ApiAuth";
import type { ApiAuthKind } from "@/ipc/bindings/ApiAuthKind";
import type { ApiValue } from "@/ipc/bindings/ApiValue";
import type { ApiVisibleVariable } from "@/ipc/bindings/ApiVisibleVariable";
import { AUTH_KINDS, visibleFields, type AuthField, type AuthSource } from "@/lib/api/auth";
import { newApiValue } from "@/lib/api/defaults";
import { copyText } from "@/lib/clipboard";
import { useUi } from "@/stores/ui";
import SecretField from "./SecretField.vue";
import VarInput from "./VarInput.vue";

const model = defineModel<ApiAuth>({ required: true });
const props = defineProps<{
  variables?: ApiVisibleVariable[];
  /** Of a collection: there is nothing to inherit from. */
  root?: boolean;
  /** What applies when it is inherited. */
  inherited?: AuthSource | null;
  /** Offers to get an OAuth 2 token. */
  canGetToken?: boolean;
  gettingToken?: boolean;
  /** To type in the page that opened in the browser. */
  deviceCode?: { userCode: string; verificationUrl: string } | null;
}>();
const emit = defineEmits<{ getToken: []; cancelToken: [] }>();
const { t } = useI18n();
const ui = useUi();
const copyCode = (code: string) => copyText(code).then(() => ui.ok(t("api.pane.auth.codeCopied")), ui.fail);
const kinds = computed(() => [
  ...AUTH_KINDS.filter((k) => !props.root || k !== "inherit").map((k) => ({ value: k, label: t(`api.pane.auth.kind.${k}`) })),
  ...(model.value.kind === "unsupported" ? [{ value: "unsupported", label: t("api.pane.auth.kind.unsupported"), disabled: true }] : []),
]);
const fields = computed(() => visibleFields(model.value));
const main = computed(() => fields.value.filter((f) => !f.extra));
const extra = computed(() => fields.value.filter((f) => f.extra));
const more = ref(false);
watch(() => model.value.kind, () => (more.value = false));

const valueOf = (name: string): ApiValue => model.value.params[name] ?? newApiValue();
const set = (name: string, value: ApiValue) => (model.value = { ...model.value, params: { ...model.value.params, [name]: value } });
const setText = (name: string, value: string) => set(name, newApiValue(value));
const labelOf = (f: AuthField) => t(`api.pane.auth.field.${f.name}`);
const optionsOf = (f: AuthField) => f.options!.map((o) => ({ value: o.value, label: o.label ? t(`api.pane.auth.option.${o.label}`) : o.value }));
const wide = (f: AuthField) => f.kind === "area" || f.kind === "flag" || f.name === "privateKey";
</script>
<template>
  <div class="@container px-3 py-3">
    <div class="flex flex-wrap items-center gap-x-3 gap-y-1.5">
      <UiSelect class="w-60!" :model-value="model.kind" :options="kinds" :label="t('api.pane.auth.label')" @update:model-value="model = { ...model, kind: $event as ApiAuthKind }" />
      <span v-if="model.kind === 'inherit' && inherited" class="min-w-0 text-muted">{{ inherited.folder === null ? t("api.pane.auth.fromCollection", { kind: t(`api.pane.auth.kind.${inherited.auth.kind}`) }) : t("api.pane.auth.fromFolder", { kind: t(`api.pane.auth.kind.${inherited.auth.kind}`), name: inherited.folder }) }}</span>
      <span v-else-if="model.kind === 'none'" class="text-muted">{{ t("api.pane.auth.noneHint") }}</span>
      <template v-else-if="model.kind === 'oauth2' && canGetToken">
        <button v-if="!gettingToken" type="button" class="btn" @click="emit('getToken')">{{ t("api.pane.auth.getToken") }}</button>
        <template v-else><button type="button" class="btn" @click="emit('cancelToken')">{{ t("common.cancel") }}</button><span role="status" class="flex items-center gap-1.5 text-muted"><UiSpinner />{{ t("api.pane.auth.gettingToken") }}</span></template>
      </template>
    </div>
    <section v-if="deviceCode && gettingToken" role="status" data-test="device-code" class="mt-3 max-w-[760px] rounded-md border border-line bg-raised px-3 py-2.5">
      <p class="text-muted">{{ t("api.pane.auth.deviceHint") }}</p>
      <div class="mt-1.5 flex flex-wrap items-center gap-2">
        <strong class="mr-2 select-text break-all font-mono text-lg font-semibold tracking-wider">{{ deviceCode.userCode }}</strong>
        <button type="button" class="btn" @click="copyCode(deviceCode.userCode)"><Copy :size="13" aria-hidden="true" />{{ t("api.pane.auth.copyCode") }}</button>
        <button v-if="/^https?:\/\//i.test(deviceCode.verificationUrl)" type="button" class="btn" @click="openUrl(deviceCode.verificationUrl).catch(ui.fail)"><ExternalLink :size="13" aria-hidden="true" />{{ t("api.pane.auth.openPage") }}</button>
      </div>
      <p class="mt-1.5 select-text break-all text-xs text-muted">{{ deviceCode.verificationUrl }}</p>
    </section>
    <p v-if="model.kind === 'unsupported'" role="note" class="mt-3 max-w-[60ch] text-danger">{{ t("api.pane.auth.unsupported") }}</p>
    <template v-for="(group, g) in [main, extra]" :key="g">
      <button v-if="g === 1 && extra.length" type="button" class="mt-3 flex items-center gap-1 text-xs font-medium text-muted hover:text-text" :aria-expanded="more" @click="more = !more"><ChevronRight :size="12" class="transition-transform" :class="more && 'rotate-90'" aria-hidden="true" />{{ t("api.pane.auth.more") }}</button>
      <div v-if="group.length && (g === 0 || more)" class="mt-3 grid max-w-[760px] gap-x-4 gap-y-2.5 @[520px]:grid-cols-2">
        <div v-for="f in group" :key="`${model.kind}.${f.name}`" :class="wide(f) && '@[520px]:col-span-2'">
          <UiSwitch v-if="f.kind === 'flag'" class="max-w-[360px]" :label="labelOf(f)" :model-value="(valueOf(f.name).value || f.initial || 'false') === 'true'" @update:model-value="setText(f.name, String($event))" />
          <UiField v-else v-slot="{ id }" :label="labelOf(f)">
            <UiSelect v-if="f.kind === 'choice'" :id="id" :model-value="valueOf(f.name).value || f.initial!" :options="optionsOf(f)" @update:model-value="setText(f.name, $event)" />
            <SecretField v-else-if="f.kind === 'secret'" :id="id" :model-value="valueOf(f.name)" :variables="variables" :multiline="f.name === 'privateKey'" @update:model-value="set(f.name, $event)" />
            <textarea v-else-if="f.kind === 'area'" :id="id" :value="valueOf(f.name).value" rows="5" class="field font-mono text-xs" spellcheck="false" :placeholder="f.initial" @input="setText(f.name, ($event.target as HTMLTextAreaElement).value)" />
            <VarInput v-else :id="id" :model-value="valueOf(f.name).value" :variables="variables" :placeholder="f.initial" @update:model-value="setText(f.name, $event)" />
          </UiField>
        </div>
      </div>
    </template>
  </div>
</template>

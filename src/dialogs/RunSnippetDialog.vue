<script setup lang="ts">
import { CircleCheck, CircleX } from "@lucide/vue";
import { computed, reactive, ref } from "vue";
import { useI18n } from "vue-i18n";
import EnvBadge from "@/components/EnvBadge.vue";
import UiCheck from "@/components/ui/UiCheck.vue";
import UiDialog from "@/components/ui/UiDialog.vue";
import UiEmpty from "@/components/ui/UiEmpty.vue";
import UiError from "@/components/ui/UiError.vue";
import UiField from "@/components/ui/UiField.vue";
import UiSpinner from "@/components/ui/UiSpinner.vue";
import { opCancel, snippetRun, type SnippetResult } from "@/ipc/commands";
import { score } from "@/lib/fuzzy";
import { isSsh } from "@/lib/host";
import { credentialValues, fillSnippet, snippetCredentials, snippetVars } from "@/lib/snippet";
import { useSubmit } from "@/lib/use-form";
import { useEntities } from "@/stores/entities";
import type { DialogMap } from "@/stores/ui";

const props = defineProps<DialogMap["runSnippet"]>();
const emit = defineEmits<{ close: [] }>();
const entities = useEntities();
const { t } = useI18n();
const { busy, error, submit } = useSubmit();

const step = ref<"setup" | "review" | "results">("setup");
const credentials = snippetCredentials(props.snippet, entities.credentialById);
const all = snippetVars(props.snippet.body);
const vars = all.filter((v) => !Object.hasOwn(credentials, v.name));
/** Name of the credential of each variable, to show in place of the value. */
const keys = Object.entries(credentials).map(([name, ref]) => ({
  name,
  label: credentialValues(entities.lists.credential).find((v) => v.ref.credentialId === ref.credentialId && v.ref.fieldId === ref.fieldId)?.label ?? "",
}));
const values = reactive<Record<string, string>>(Object.fromEntries(vars.map((v) => [v.name, v.initial])));
const command = computed(() => fillSnippet(props.snippet.body, { ...values, ...Object.fromEntries(keys.map((k) => [k.name, `‹${k.label}›`])) }));
const missing = computed(() => vars.filter((v) => !values[v.name]).map((v) => v.name));
const selected = ref(new Set(props.hostIds));
const filter = ref("");
const hosts = computed(() => entities.lists.host.filter((h) => isSsh(h) && (!filter.value.trim() || score(filter.value, [h.name, h.address, ...h.tags].join(" ")) > 0)));
const targets = computed(() => entities.lists.host.filter((h) => selected.value.has(h.id)));
const production = computed(() => targets.value.filter((h) => h.environment === "production"));
const acceptProd = ref(false);
const opId = crypto.randomUUID();
const results = reactive(new Map<string, SnippetResult>());

function toggle(id: string, on: boolean) {
  const next = new Set(selected.value);
  if (on) next.add(id);
  else next.delete(id);
  selected.value = next;
}
const allShown = computed({
  get: () => {
    const n = hosts.value.filter((h) => selected.value.has(h.id)).length;
    return n === 0 ? false : n === hosts.value.length ? true : "indeterminate";
  },
  set: (v) => {
    const next = new Set(selected.value);
    for (const h of hosts.value) if (v) next.add(h.id); else next.delete(h.id);
    selected.value = next;
  },
});
function run() {
  results.clear();
  step.value = "results";
  void submit(() => snippetRun({ body: props.snippet.body, values: { ...values }, credentials }, targets.value.map((h) => h.id), opId, (r) => results.set(r.hostId, r)));
}
const good = (r: SnippetResult) => r.error === null && r.exitCode === 0;
</script>
<template>
  <UiDialog :title="snippet.name" :description="snippet.description || undefined" :width="640" :tone="step === 'review' && production.length ? 'prod' : undefined" :strict="busy" @close="emit('close')">
    <template v-if="step === 'setup'">
      <div v-if="vars.length" class="mb-4 grid grid-cols-2 gap-x-4 gap-y-3">
        <UiField v-for="v in vars" :key="v.name" v-slot="{ id }" :label="v.name"><input :id="id" v-model="values[v.name]" type="text" class="field font-mono" spellcheck="false" autocomplete="off" /></UiField>
      </div>
      <p v-if="keys.length" class="mb-4 text-xs text-muted">{{ t("snippet.usesKeys") }} <span v-for="(k, i) in keys" :key="k.name">{{ i ? ", " : "" }}<span class="font-mono">{{ k.name }}</span> ({{ k.label }})</span></p>
      <div class="mb-1.5 flex items-center gap-3">
        <UiCheck v-model="allShown" :label="t('snippet.targets', { n: selected.size }, selected.size)" class="font-semibold" />
        <input v-model="filter" type="text" class="field ml-auto max-w-56" :placeholder="t('snippet.filterHosts')" :aria-label="t('snippet.filterHosts')" />
      </div>
      <UiEmpty v-if="!hosts.length" small :title="t('sidebar.nothing')" />
      <ul v-else class="max-h-[300px] overflow-y-auto rounded-md border border-line">
        <li v-for="h in hosts" :key="h.id" class="flex h-[30px] items-center gap-2 border-b border-line px-2.5 last:border-0">
          <UiCheck class="min-w-0 flex-1" :model-value="selected.has(h.id)" :label="h.name" @update:model-value="toggle(h.id, $event === true)" />
          <span class="truncate font-mono text-xs text-muted">{{ h.address }}</span><EnvBadge :env="h.environment" />
        </li>
      </ul>
    </template>
    <template v-else-if="step === 'review'">
      <p class="mb-1 text-xs font-medium text-muted">{{ t("snippet.command") }}</p>
      <pre class="max-h-44 overflow-auto whitespace-pre-wrap rounded-md border border-line bg-raised px-3 py-2 font-mono text-xs [overflow-wrap:anywhere]">{{ command }}</pre>
      <p v-if="missing.length" class="mt-2 text-danger">{{ t("snippet.missing", { names: missing.join(", ") }) }}</p>
      <p class="mb-1 mt-4 text-xs font-medium text-muted">{{ t("snippet.willRun", { n: targets.length }, targets.length) }}</p>
      <ul class="max-h-56 overflow-y-auto rounded-md border border-line">
        <li v-for="h in targets" :key="h.id" class="flex h-[28px] items-center gap-2 border-b border-line px-2.5 last:border-0"><span class="flex-1 truncate">{{ h.name }}</span><span class="font-mono text-xs text-muted">{{ entities.userOf(h) }}@{{ h.address }}</span><EnvBadge :env="h.environment" /></li>
      </ul>
      <UiCheck v-if="production.length" v-model="acceptProd" class="mt-3 font-semibold" :label="t('snippet.acceptProd', { n: production.length }, production.length)" />
    </template>
    <template v-else>
      <UiError v-if="error" class="mb-3" :error="error" inline />
      <ul class="flex flex-col gap-2">
        <li v-for="h in targets" :key="h.id" class="rounded-md border border-line bg-raised">
          <p class="flex h-[30px] items-center gap-2 px-2.5">
            <template v-if="results.get(h.id)"><CircleCheck v-if="good(results.get(h.id)!)" :size="14" class="text-accent" aria-hidden="true" /><CircleX v-else :size="14" class="text-danger" aria-hidden="true" /></template>
            <UiSpinner v-else-if="busy" />
            <span class="flex-1 truncate font-semibold">{{ h.name }}</span>
            <span class="text-xs text-muted">{{ !results.get(h.id) ? t(busy ? "snippet.running" : "snippet.noAnswer") : results.get(h.id)!.error ? t("snippet.failed") : t("snippet.exit", { code: results.get(h.id)!.exitCode ?? "?" }) }}</span>
          </p>
          <pre v-if="results.get(h.id) && (results.get(h.id)!.error || results.get(h.id)!.stdout || results.get(h.id)!.stderr)" class="max-h-52 overflow-auto whitespace-pre-wrap border-t border-line px-2.5 py-1.5 font-mono text-xs [overflow-wrap:anywhere]"><span v-if="results.get(h.id)!.error" class="text-danger">{{ results.get(h.id)!.error }}</span>{{ results.get(h.id)!.stdout }}<span v-if="results.get(h.id)!.stderr" class="text-danger">{{ results.get(h.id)!.stderr }}</span></pre>
        </li>
      </ul>
    </template>
    <template #footer>
      <template v-if="step === 'setup'">
        <button type="button" class="btn" @click="emit('close')">{{ t("common.cancel") }}</button>
        <button type="button" class="btn btn-primary" :disabled="!selected.size" @click="((step = 'review'), (acceptProd = false))">{{ t("snippet.review") }}</button>
      </template>
      <template v-else-if="step === 'review'">
        <button type="button" class="btn" @click="step = 'setup'">{{ t("common.back") }}</button>
        <button type="button" class="btn btn-primary" :disabled="production.length > 0 && !acceptProd" @click="run">{{ t("snippet.runOn", { n: targets.length }, targets.length) }}</button>
      </template>
      <button v-else-if="busy" type="button" class="btn" @click="opCancel(opId)">{{ t("common.cancel") }}</button>
      <button v-else type="button" class="btn" @click="emit('close')">{{ t("common.close") }}</button>
    </template>
  </UiDialog>
</template>

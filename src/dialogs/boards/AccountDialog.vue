<script setup lang="ts">
import { ExternalLink, SquareKanban } from "@lucide/vue";
import { openUrl } from "@tauri-apps/plugin-opener";
import { computed, onBeforeUnmount, reactive, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import TokenTestResult from "@/components/accounts/TokenTestResult.vue";
import TokenTutorial from "@/components/accounts/TokenTutorial.vue";
import SecretInput from "@/components/SecretInput.vue";
import UiCheck from "@/components/ui/UiCheck.vue";
import UiDialog from "@/components/ui/UiDialog.vue";
import UiError from "@/components/ui/UiError.vue";
import UiField from "@/components/ui/UiField.vue";
import UiSpinner from "@/components/ui/UiSpinner.vue";
import type { BoardAccount } from "@/ipc/bindings/BoardAccount";
import type { BoardTool } from "@/ipc/bindings/BoardTool";
import { boardTest, opCancel } from "@/ipc/commands";
import { newAccount, tidyUrl, tokenPage, TOOL_NAMES, TOOLS, TRELLO_KEY_PAGE } from "@/lib/boards/accounts";
import { newId } from "@/lib/layout";
import { saveWithSecrets, secretDraft } from "@/lib/secrets";
import { useSubmit } from "@/lib/use-form";
import { useBoards } from "@/stores/boards";
import { useEntities } from "@/stores/entities";
import { useUi, type DialogMap } from "@/stores/ui";

const props = defineProps<DialogMap["boardAccount"]>();
const emit = defineEmits<{ close: [] }>();
const { t } = useI18n();
const entities = useEntities();
const ui = useUi();
const saving = useSubmit();
const testing = useSubmit();
const form = reactive<BoardAccount>({ ...(props.value ?? newAccount()) });
const initial = { ...form };
const secret = ref(secretDraft(form.secretId));
const chosen = ref(!!props.value);
const touched = ref(false);
const tested = ref<string | null>(null);

function choose(tool: BoardTool) {
  if (!form.name.trim() || form.name === TOOL_NAMES[form.tool]) form.name = TOOL_NAMES[tool];
  form.tool = tool;
  chosen.value = true;
}
watch([form, secret], () => (tested.value = null), { deep: true });

const asksUrl = computed(() => form.tool !== "trello");
const asksEmail = computed(() => form.tool === "jira");
/** Trello identifies the app by a key. The one of Portopus is used unless the user has their own. */
const boards = useBoards();
void boards.loadCapabilities().catch(ui.fail);
const appKey = computed(() => boards.can("trello").appKey);
const ownKey = ref(!!form.apiKey);
const asksKey = computed(() => form.tool === "trello" && (ownKey.value || !appKey.value));
const key = computed(() => (asksKey.value ? form.apiKey.trim() : (appKey.value ?? "")));
const openKeys = () => void openUrl(TRELLO_KEY_PAGE).catch(ui.fail);
const url = computed(() => tidyUrl(form.tool, form.url));
const hasSecret = computed(() => !!secret.value.value || (!!secret.value.id && !secret.value.removed));
const reachable = computed(() => url.value !== null && hasSecret.value && (!asksEmail.value || !!form.username.trim()) && (form.tool !== "trello" || !!key.value));
const required = (value: unknown) => (touched.value && !value ? t("form.required") : null);

const STEPS: Record<BoardTool, string[]> = { jira: ["open", "create", "name", "copy"], azureDevops: ["open", "scopes", "name", "copy"], trello: ["open", "allow", "copy"] };
const PROBLEMS: Record<BoardTool, string[]> = { jira: ["refused", "blocked", "sso"], azureDevops: ["organization", "blocked", "sso"], trello: ["code"] };
const ways = computed(() => [
  { id: form.tool, label: t(`boards.account.tutorial.${form.tool}.label`), steps: STEPS[form.tool].map((s) => t(`boards.account.tutorial.${form.tool}.${s}`)), url: tokenPage(form.tool, form.url, key.value) },
]);
const problems = computed(() => PROBLEMS[form.tool].map((p) => ({ when: t(`boards.account.problem.${p}.when`), then: t(`boards.account.problem.${p}.then`) })));

const draft = (): BoardAccount => ({ ...form, name: form.name.trim(), url: url.value ?? "", username: asksEmail.value ? form.username.trim() : "", apiKey: asksKey.value ? form.apiKey.trim() : "", secretId: secret.value.removed ? null : secret.value.id, expiresAt: form.expiresAt || null });
let current: string | null = null;
onBeforeUnmount(() => current && void opCancel(current).catch(() => undefined));
const test = () => {
  touched.value = true;
  if (!reachable.value) return;
  void testing.submit(async () => {
    tested.value = null;
    current = newId();
    try {
      tested.value = (await boardTest(draft(), secret.value.value || null, current)).name;
    } finally {
      current = null;
    }
  });
};
const save = () => {
  touched.value = true;
  if (!reachable.value || !form.name.trim()) return;
  void saving.submit(async () => {
    const saved = await saveWithSecrets([secret.value], ([secretId]) => entities.save("boardAccount", { ...draft(), secretId }));
    emit("close");
    // A new account is of no use without boards.
    if (!initial.id) ui.open("boardPick", { accountId: saved.id });
  });
};
const failure = computed(() => saving.error.value ?? testing.error.value);
</script>
<template>
  <UiDialog v-if="!chosen" :title="t('boards.account.new')" :description="t('boards.account.newBody')" :width="640" @close="emit('close')">
    <ul class="grid grid-cols-[repeat(auto-fill,minmax(180px,1fr))] gap-2">
      <li v-for="k in TOOLS" :key="k">
        <button type="button" class="flex h-full w-full items-start gap-2.5 rounded-md border border-line bg-raised px-3 py-2.5 text-left hover:border-edge hover:bg-hover" @click="choose(k)">
          <SquareKanban :size="18" :stroke-width="1.5" class="mt-px shrink-0 text-muted" aria-hidden="true" />
          <span class="min-w-0"><span class="block font-semibold">{{ TOOL_NAMES[k] }}</span><span class="block text-xs text-muted">{{ t(`boards.account.about.${k}`) }}</span></span>
        </button>
      </li>
    </ul>
  </UiDialog>
  <UiDialog v-else :title="form.id ? t('boards.account.edit', { name: initial.name }) : t('boards.account.newOf', { name: TOOL_NAMES[form.tool] })" :width="600" @close="emit('close')">
    <form id="board-account-form" class="flex flex-col gap-4" novalidate @submit.prevent="save">
      <div class="grid grid-cols-2 gap-x-4 gap-y-3">
        <UiField v-slot="{ id, invalid }" class="col-span-2" :label="t('common.name')" :error="required(form.name.trim())"><input :id="id" v-model="form.name" type="text" class="field" autocomplete="off" :aria-invalid="invalid" /></UiField>
        <UiField v-if="asksUrl" v-slot="{ id, invalid, describedby }" class="col-span-2" :label="t(`boards.account.url.${form.tool}`)" :hint="t(`boards.account.urlHint.${form.tool}`)" :error="touched && url === null ? t(`boards.account.urlError.${form.tool}`) : null"><input :id="id" v-model="form.url" type="url" class="field font-mono" autocomplete="off" spellcheck="false" :aria-invalid="invalid" :aria-describedby="describedby" /></UiField>
        <UiField v-if="asksEmail" v-slot="{ id, invalid }" class="col-span-2" :label="t('boards.account.email')" :error="required(form.username.trim())"><input :id="id" v-model="form.username" type="email" class="field" autocomplete="off" spellcheck="false" :aria-invalid="invalid" /></UiField>
        <UiField v-if="asksKey" v-slot="{ id, invalid, describedby }" class="col-span-2" :label="t('boards.account.apiKey')" :hint="t('boards.account.apiKeyHint')" :error="required(key)">
          <div class="flex gap-2"><input :id="id" v-model="form.apiKey" type="text" class="field font-mono" autocomplete="off" spellcheck="false" :aria-invalid="invalid" :aria-describedby="describedby" /><button type="button" class="btn" @click="openKeys"><ExternalLink :size="14" aria-hidden="true" />{{ t("boards.account.openKeys") }}</button></div>
        </UiField>
        <UiCheck v-if="form.tool === 'trello' && appKey" class="col-span-2" :model-value="ownKey" :label="t('boards.account.ownKey')" @update:model-value="ownKey = $event === true" />
      </div>
      <TokenTutorial :ways="ways" :problems="problems" />
      <div class="grid grid-cols-2 gap-x-4 gap-y-3">
        <UiField v-slot="{ id, invalid }" class="col-span-2" :label="t('boards.account.token')" :error="required(hasSecret)"><SecretInput :id="id" v-model="secret" :invalid="invalid" /></UiField>
        <UiField v-if="form.tool !== 'trello'" v-slot="{ id, describedby }" :label="t('boards.account.expires')" optional :hint="t('boards.account.expiresHint')"><input :id="id" type="date" class="field" :value="form.expiresAt ?? ''" :aria-describedby="describedby" @input="form.expiresAt = ($event.target as HTMLInputElement).value || null" /></UiField>
      </div>
      <TokenTestResult v-if="tested !== null" :user="tested" :expires="form.expiresAt" :missing="[]" />
      <UiError v-if="failure" :error="failure" inline />
    </form>
    <template #footer>
      <button type="button" class="btn" :disabled="testing.busy.value" @click="test"><UiSpinner v-if="testing.busy.value" />{{ t("boards.account.test") }}</button>
      <button v-if="!form.id" type="button" class="btn btn-quiet" @click="chosen = false">{{ t("boards.account.otherTool") }}</button>
      <span class="flex-1" />
      <button type="button" class="btn" @click="emit('close')">{{ t("common.cancel") }}</button>
      <button type="submit" form="board-account-form" class="btn btn-primary" :disabled="saving.busy.value">{{ t("common.save") }}</button>
    </template>
  </UiDialog>
</template>

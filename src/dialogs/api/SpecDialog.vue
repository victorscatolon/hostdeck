<script setup lang="ts">
import { open } from "@tauri-apps/plugin-dialog";
import { computed, onMounted, ref, shallowRef } from "vue";
import { useI18n } from "vue-i18n";
import UiCheck from "@/components/ui/UiCheck.vue";
import UiDialog from "@/components/ui/UiDialog.vue";
import UiEmpty from "@/components/ui/UiEmpty.vue";
import ApiError from "@/components/api/fields/ApiError.vue";
import UiSpinner from "@/components/ui/UiSpinner.vue";
import type { ApiImportSource } from "@/ipc/bindings/ApiImportSource";
import type { ApiSpecChange } from "@/ipc/bindings/ApiSpecChange";
import type { ApiSpecChangeKind } from "@/ipc/bindings/ApiSpecChangeKind";
import type { AppError } from "@/ipc/bindings/AppError";
import { apiSpecApply, apiSpecCompare } from "@/ipc/commands";
import { toAppError } from "@/lib/errors";
import { useSubmit } from "@/lib/use-form";
import { useApi } from "@/stores/api";
import { useUi, type DialogMap } from "@/stores/ui";
/** Compares a collection with a newer version of the specification it came from. */
const props = defineProps<DialogMap["apiSpec"]>();
const emit = defineEmits<{ close: [] }>();
const { t } = useI18n();
const api = useApi();
const ui = useUi();
const { busy, error, submit } = useSubmit();
const name = computed(() => api.collectionById.get(props.collectionId)?.name ?? "");
const source = shallowRef<ApiImportSource | null>(null);
const changes = shallowRef<ApiSpecChange[] | null>(null);
const failure = shallowRef<AppError | null>(null);
const chosen = ref(new Set<string>());
const forced = ref(new Set<string>());
const KINDS: ApiSpecChangeKind[] = ["added", "changed", "removed"];
const groups = computed(() => KINDS.map((kind) => ({ kind, items: changes.value?.filter((c) => c.kind === kind) ?? [] })).filter((g) => g.items.length));
let turn = 0;
async function compare() {
  const mine = ++turn;
  changes.value = failure.value = null;
  try {
    const found = await apiSpecCompare(props.collectionId, source.value);
    if (mine !== turn) return;
    changes.value = found;
    forced.value = new Set();
    // Removing is left for the user to choose: the request may still be useful.
    chosen.value = new Set(found.filter((c) => c.kind !== "removed").map((c) => c.operation));
  } catch (e) {
    if (mine === turn) failure.value = toAppError(e);
  }
}
onMounted(compare);
async function pick() {
  const path = await open({ multiple: false, filters: [{ name: "OpenAPI", extensions: ["json", "yaml", "yml"] }] });
  if (!path) return;
  source.value = { type: "paths", value: [path] };
  await compare();
}
async function address() {
  const url = await ui.prompt({ title: t("api.shell.spec.address"), label: t("host.address"), value: "https://", confirmLabel: t("api.shell.import.download") });
  if (!url) return;
  source.value = { type: "url", value: url.trim() };
  await compare();
}
const flip = (set: Set<string>, id: string, on: boolean) => {
  const next = new Set(set);
  if (on) next.add(id);
  else next.delete(id);
  return next;
};
const apply = () =>
  submit(async () => {
    await apiSpecApply(props.collectionId, source.value, [...chosen.value].map((operation) => ({ operation, force: forced.value.has(operation) })));
    ui.ok(t("api.shell.spec.done", { n: chosen.value.size }, chosen.value.size));
    emit("close");
  });
</script>
<template>
  <UiDialog :title="t('api.shell.spec.title', { name })" :description="t('api.shell.spec.body')" :width="680" @close="emit('close')">
    <div class="mb-3 flex items-center gap-2">
      <span class="min-w-0 flex-1 truncate text-xs text-muted" :class="source && 'font-mono'">{{ source ? (source.type === "paths" ? source.value[0] : source.value) : t("api.shell.spec.origin") }}</span>
      <button type="button" class="btn" :disabled="busy" @click="pick">{{ t("api.shell.spec.file") }}</button>
      <button type="button" class="btn" :disabled="busy" @click="address">{{ t("api.shell.spec.address") }}</button>
    </div>
    <UiEmpty v-if="failure?.code === 'notFound' && !source" class="mx-0! px-0!" small :title="t('api.shell.spec.none')" :body="t('api.shell.spec.noneBody')" />
    <ApiError v-else-if="failure" :error="failure" :on-retry="compare" />
    <p v-else-if="!changes" class="flex items-center gap-2 py-6 text-muted"><UiSpinner />{{ t("api.shell.spec.comparing") }}</p>
    <UiEmpty v-else-if="!changes.length" class="mx-0! px-0!" small :title="t('api.shell.spec.same')" />
    <div v-else class="flex max-h-[52vh] flex-col gap-3 overflow-y-auto">
      <section v-for="g in groups" :key="g.kind">
        <h3 class="mb-1 text-xs font-semibold text-muted">{{ t(`api.shell.spec.kind.${g.kind}`, { n: g.items.length }, g.items.length) }}</h3>
        <ul class="rounded-md border border-line">
          <li v-for="c in g.items" :key="c.operation" class="flex items-start gap-2.5 border-b border-line px-3 py-2 last:border-0">
            <UiCheck class="mt-px" :model-value="chosen.has(c.operation)" :aria-label="c.operation" @update:model-value="chosen = flip(chosen, c.operation, $event === true)" />
            <div class="min-w-0 flex-1">
              <p class="flex items-baseline gap-2"><span class="font-medium">{{ c.name }}</span><span class="min-w-0 truncate font-mono text-xs text-muted">{{ c.operation }}</span></p>
              <p v-if="c.fields.length" class="mt-0.5 flex flex-wrap gap-1 text-xs">
                <span v-for="f in c.fields" :key="f" class="rounded-sm border px-1 font-mono text-2xs" :class="c.edited.includes(f) ? 'border-accent text-text' : 'border-line text-muted'">{{ f }}<template v-if="c.edited.includes(f)"> · {{ t("api.shell.spec.edited") }}</template></span>
              </p>
              <UiCheck v-if="c.edited.length" class="mt-1.5 text-xs" :model-value="forced.has(c.operation)" :disabled="!chosen.has(c.operation)" :label="t('api.shell.spec.force')" @update:model-value="forced = flip(forced, c.operation, $event === true)" />
            </div>
          </li>
        </ul>
      </section>
    </div>
    <ApiError v-if="error" class="mt-3" :error="error" />
    <template #footer>
      <button type="button" class="btn" @click="emit('close')">{{ t("common.cancel") }}</button>
      <button type="button" class="btn btn-primary" :disabled="busy || !chosen.size || !changes" @click="apply"><UiSpinner v-if="busy" />{{ t("api.shell.spec.apply", { n: chosen.size }, chosen.size) }}</button>
    </template>
  </UiDialog>
</template>

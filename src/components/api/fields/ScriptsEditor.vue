<script setup lang="ts">
import { ChevronDown } from "@lucide/vue";
import { computed, nextTick, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import UiMenu from "@/components/ui/UiMenu.vue";
import type { ApiScripts } from "@/ipc/bindings/ApiScripts";
import type { ApiVisibleVariable } from "@/ipc/bindings/ApiVisibleVariable";
import { SNIPPETS } from "@/lib/api/snippets";
import { LazyCodeEditor, type CodeEditorHandle } from "./lazy";
import SegmentedTabs from "./SegmentedTabs.vue";

type Part = "preRequest" | "test";
/** Fills the height of its parent. */
const model = defineModel<ApiScripts>({ required: true });
const part = defineModel<Part>("part", { default: "preRequest" });
const props = defineProps<{ variables?: ApiVisibleVariable[]; /** Line to go to, such as that of an error. */ line?: number | null; /** Whose scripts these are, when not of a request. */ level?: "collection" | "folder" }>();
const emit = defineEmits<{ send: []; save: []; reached: [] }>();
const { t } = useI18n();
const editor = ref<CodeEditorHandle | null>(null);
const tabs = computed(() => (["preRequest", "test"] as const).map((id) => ({ id, label: t(`api.pane.scripts.${id}`), dot: !!model.value[id].trim() })));
const snippets = computed(() => SNIPPETS[part.value].map((s) => ({ label: t(`api.pane.snippet.${s.id}`), run: () => editor.value?.insert(s.code) })));
watch([() => props.line, editor], async ([line]) => {
  if (!line || !editor.value) return;
  // The other script may be entering the editor at this moment.
  await nextTick();
  editor.value.goTo(line);
  emit("reached");
});
</script>
<template>
  <div class="flex h-full min-h-0 flex-col">
    <div class="flex h-[30px] shrink-0 items-center gap-1 px-2">
      <SegmentedTabs v-model="part" :items="tabs" :label="t('api.pane.scripts.label')" />
      <span class="min-w-0 flex-1 truncate px-1 text-xs text-faint">{{ t(`api.pane.scripts.${part}Hint.${level ?? "request"}`) }}</span>
      <UiMenu :items="snippets" align="end"><button type="button" class="btn btn-quiet h-[22px]! px-2! text-xs text-muted">{{ t("api.pane.scripts.snippets") }}<ChevronDown :size="12" aria-hidden="true" /></button></UiMenu>
    </div>
    <div class="min-h-0 flex-1">
      <LazyCodeEditor :key="part" ref="editor" :model-value="model[part]" language="javascript" :stage="part" :variables="variables" :label="t(`api.pane.scripts.${part}`)" :placeholder="t(`api.pane.scripts.${part}Placeholder`)" @update:model-value="model = { ...model, [part]: $event }" @send="emit('send')" @save="emit('save')" />
    </div>
  </div>
</template>

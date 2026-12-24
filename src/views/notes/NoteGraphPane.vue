<script setup lang="ts">
import { ListTree, SlidersHorizontal, Waypoints } from "@lucide/vue";
import { computed, nextTick, onBeforeUnmount, reactive, ref, shallowRef, watch } from "vue";
import { useI18n } from "vue-i18n";
import GraphCanvas from "@/components/notes/graph/GraphCanvas.vue";
import GraphList from "@/components/notes/graph/GraphList.vue";
import IconButton from "@/components/ui/IconButton.vue";
import UiCheck from "@/components/ui/UiCheck.vue";
import UiEmpty from "@/components/ui/UiEmpty.vue";
import UiError from "@/components/ui/UiError.vue";
import UiField from "@/components/ui/UiField.vue";
import UiSpinner from "@/components/ui/UiSpinner.vue";
import type { AppError } from "@/ipc/bindings/AppError";
import type { NoteGraph } from "@/ipc/bindings/NoteGraph";
import type { NoteGraphNode } from "@/ipc/bindings/NoteGraphNode";
import { notesGraph } from "@/ipc/commands";
import { toAppError } from "@/lib/errors";
import { formatNumber } from "@/lib/format";
import type { PaneSpec } from "@/lib/layout";
import { openItem, openLink } from "@/lib/notes/actions";
import { splitOf } from "@/lib/notes/markdown/open";
import { useNotes } from "@/stores/notes";
import { useTabs } from "@/stores/tabs";

const props = defineProps<{ leafId: string; pane: Extract<PaneSpec, { kind: "noteGraph" }>; visible: boolean; active: boolean }>();
const { t } = useI18n();
const notes = useNotes();
const SAVED = "notes.graph";
const TOGGLES = ["tags", "files", "unresolved", "orphans"] as const;
/** Only the switches are remembered: a query is text of the user and stays out of the plain storage. */
function savedToggles(): Partial<Record<(typeof TOGGLES)[number], boolean>> {
  try {
    const value: unknown = JSON.parse(localStorage.getItem(SAVED) ?? "{}");
    return typeof value === "object" && value !== null ? Object.fromEntries(Object.entries(value).filter(([, v]) => typeof v === "boolean")) : {};
  } catch {
    return {};
  }
}
const options = reactive({ tags: false, files: false, unresolved: true, orphans: true, ...savedToggles(), depth: 1, query: "" });
const graph = shallowRef<NoteGraph | null>(null);
const error = shallowRef<AppError | null>(null);
const filters = ref(false);
const list = ref(false);
const drawing = ref<InstanceType<typeof GraphCanvas> | null>(null);
const name = computed(() => (props.pane.noteId ? notes.noteById.get(props.pane.noteId)?.name : notes.notebooks.find((n) => n.id === props.pane.notebookId)?.name) ?? "");
const title = computed(() => t(props.pane.noteId ? "notes.canvas.graph.local" : "notes.canvas.graph.global", { name: name.value }));

let turn = 0;
let timer: ReturnType<typeof setTimeout> | undefined;
/** Changed while hidden: read again when shown. */
let stale = false;
async function load() {
  clearTimeout(timer);
  stale = false;
  const mine = ++turn;
  try {
    const got = await notesGraph(props.pane.notebookId, { center: props.pane.noteId, depth: options.depth, tags: options.tags, files: options.files, unresolved: options.unresolved, orphans: options.orphans, query: options.query.trim() });
    if (mine !== turn) return;
    graph.value = got;
    error.value = null;
  } catch (e) {
    if (mine === turn) error.value = toAppError(e);
  }
}
const later = (ms: number) => {
  clearTimeout(timer);
  timer = setTimeout(() => (props.visible ? void load() : (stale = true)), ms);
};
watch(() => [props.pane.notebookId, props.pane.noteId], load, { immediate: true });
watch(() => [options.tags, options.files, options.unresolved, options.orphans, options.depth], () => {
  localStorage.setItem(SAVED, JSON.stringify(Object.fromEntries(TOGGLES.map((k) => [k, options[k]]))));
  void load();
});
watch(() => options.query, () => later(300));
watch(() => notes.changes, () => later(800));
watch(() => props.visible, (v) => v && stale && void load());

function open(node: NoteGraphNode, e: Event) {
  const split = splitOf(e);
  if (node.kind === "note") void openItem({ type: "note", id: node.id }, { split });
  else if (node.kind === "file") void openItem({ type: "file", id: node.id }, { split });
  // A link to a note that does not exist creates it, as it does in the text.
  else if (node.kind === "unresolved") void openLink(props.pane.notebookId, props.pane.noteId, node.id, { split });
  else {
    options.query = `tag:#${node.id.replace(/^#/, "")}`;
    filters.value = true;
  }
}
const LEGEND = ["note", "file", "tag", "unresolved"] as const;
const legend = computed(() => LEGEND.filter((k) => graph.value?.nodes.some((n) => n.kind === k)));
const summary = computed(() => t("notes.canvas.graph.summary", { nodes: formatNumber(graph.value?.nodes.length ?? 0), links: formatNumber(graph.value?.edges.length ?? 0) }));
const drawingLabel = computed(() => `${title.value}. ${t("notes.canvas.graph.drawing", { nodes: graph.value?.nodes.length ?? 0, links: graph.value?.edges.length ?? 0 })}`);
const query = ref<HTMLInputElement | null>(null);
const off = useTabs().register(props.leafId, {
  focus: () => drawing.value?.focus(),
  find: () => {
    filters.value = true;
    void nextTick(() => query.value?.focus());
  },
});
onBeforeUnmount(() => {
  off();
  clearTimeout(timer);
  turn++;
});
</script>
<template>
  <div class="flex h-full min-h-0">
    <Teleport defer :to="`#pane-tools-${leafId}`">
      <IconButton :icon="list ? Waypoints : ListTree" :size="14" :label="t(list ? 'notes.canvas.graph.asGraph' : 'notes.canvas.graph.asList')" @click="list = !list" />
      <IconButton :icon="SlidersHorizontal" :size="14" :label="t('notes.canvas.graph.filters')" :aria-pressed="filters" @click="filters = !filters" />
    </Teleport>
    <div class="relative min-w-0 flex-1">
      <UiError v-if="error" :error="error" @retry="load" />
      <p v-else-if="!graph" class="flex items-center gap-2 p-4 text-muted"><UiSpinner />{{ t("common.loading") }}</p>
      <UiEmpty v-else-if="!graph.nodes.length" :icon="Waypoints" :title="t('notes.canvas.graph.empty')" :body="t('notes.canvas.graph.emptyBody')" />
      <GraphList v-else-if="list" :graph="graph" :label="title" @open="open" />
      <template v-else>
        <GraphCanvas ref="drawing" :graph="graph" :current="pane.noteId" :visible="visible" :label="drawingLabel" @open="open" />
        <div class="pointer-events-none absolute bottom-2 left-2 rounded-lg border border-line bg-raised px-2.5 py-1.5 text-xs text-muted">
          <ul :aria-label="t('notes.canvas.graph.legend')" class="flex flex-wrap gap-x-3">
            <li v-if="pane.noteId" class="flex items-center gap-1.5"><i class="mark current" />{{ t("notes.canvas.graph.current") }}</li>
            <li v-for="k in legend" :key="k" class="flex items-center gap-1.5"><i class="mark" :class="k" />{{ t(`notes.canvas.graph.kinds.${k}`) }}</li>
          </ul>
          <p class="mt-0.5 tabular-nums text-faint">{{ summary }}</p>
        </div>
      </template>
    </div>
    <aside v-if="filters" class="w-[min(260px,50%)] shrink-0 space-y-3 overflow-y-auto border-l border-line bg-panel p-3" :aria-label="t('notes.canvas.graph.filters')">
      <UiField v-slot="{ id, describedby }" :label="t('notes.canvas.graph.query')" :hint="t('notes.canvas.graph.queryHint')"><input :id="id" ref="query" v-model="options.query" type="text" class="field" spellcheck="false" :aria-describedby="describedby" /></UiField>
      <UiField v-if="pane.noteId" v-slot="{ id }" :label="`${t('notes.canvas.graph.depth')}: ${options.depth}`"><input :id="id" v-model.number="options.depth" type="range" min="1" max="5" step="1" class="w-full accent-accent" /></UiField>
      <div class="flex flex-col gap-2">
        <template v-for="k in TOGGLES" :key="k"><UiCheck v-if="k !== 'orphans' || !pane.noteId" :model-value="options[k]" :label="t(`notes.canvas.graph.${k}`)" @update:model-value="options[k] = $event === true" /></template>
      </div>
    </aside>
  </div>
</template>
<style scoped>
/* Same shapes and colours as the drawing. */
.mark {
  width: 9px;
  height: 9px;
  border-radius: 50%;
  background: var(--muted);
}
.mark.current {
  background: var(--accent);
}
.mark.file {
  border-radius: 0;
  background: var(--tag-olive);
}
.mark.tag {
  border-radius: 0;
  background: var(--tag-blue);
  transform: rotate(45deg) scale(0.85);
}
.mark.unresolved {
  border: 1.5px solid var(--faint);
  background: none;
}
</style>

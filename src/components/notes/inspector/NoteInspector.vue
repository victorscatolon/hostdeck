<script setup lang="ts">
import { ArrowUpRight, FilePlus, FileText, Folder, History, Info, Link2, ListTree, Paperclip } from "@lucide/vue";
import { computed, defineAsyncComponent, onBeforeUnmount, ref, shallowRef, watch } from "vue";
import { useI18n } from "vue-i18n";
import { compact } from "@/lib/platform";
import type { NoteLinks } from "@/ipc/bindings/NoteLinks";
import type { NoteMatch } from "@/ipc/bindings/NoteMatch";
import type { NoteMatches } from "@/ipc/bindings/NoteMatches";
import type { NoteOutgoing } from "@/ipc/bindings/NoteOutgoing";
import { noteLinks, notesLinkText, noteUnlinked } from "@/ipc/commands";
import { formatBytes, formatDate } from "@/lib/format";
import { openLink } from "@/lib/notes/actions";
import { openNoteDoc, type NoteDocHandle } from "@/lib/notes/doc";
import { linkMention } from "@/lib/notes/mentions";
import { useNotes } from "@/stores/notes";
import { useTabs } from "@/stores/tabs";
import { useUi } from "@/stores/ui";
import MatchList from "../MatchList.vue";

// The parser is only needed by the outline.
const OutlineList = defineAsyncComponent(() => import("./OutlineList.vue"));
const props = defineProps<{ leafId: string; doc: NoteDocHandle; visible: boolean }>();
const notes = useNotes();
const tabs = useTabs();
const ui = useUi();
const { t } = useI18n();
const { meta, body } = props.doc;

const TAB = "notes.inspectorTab";
const all = [
  { id: "backlinks", icon: Link2 },
  { id: "outgoing", icon: ArrowUpRight },
  { id: "outline", icon: ListTree },
  { id: "info", icon: Info },
] as const;
type TabId = (typeof all)[number]["id"];
const choices = computed(() => all.filter((x) => x.id !== "outline" || meta.value?.format === "markdown"));
const chosen = ref<TabId>(all.find((x) => x.id === localStorage.getItem(TAB))?.id ?? "backlinks");
const tab = computed(() => (choices.value.some((x) => x.id === chosen.value) ? chosen.value : "backlinks"));
const strip = ref<HTMLElement | null>(null);
function select(id: TabId) {
  chosen.value = id;
  localStorage.setItem(TAB, id);
}
function step(by: number) {
  const list = choices.value;
  select(list[(list.findIndex((x) => x.id === tab.value) + by + list.length) % list.length].id);
  requestAnimationFrame(() => strip.value?.querySelector<HTMLElement>('[aria-selected="true"]')?.focus());
}

const links = shallowRef<NoteLinks | null>(null);
const unlinked = shallowRef<NoteMatches[] | null>(null);
let run = 0;
async function load() {
  const mine = ++run;
  try {
    const found = await noteLinks(props.doc.id);
    if (mine !== run) return;
    links.value = found;
    // Scans every note: only when it is on the screen.
    if (tab.value !== "backlinks") return;
    const mentions = await noteUnlinked(props.doc.id);
    if (mine === run) unlinked.value = mentions;
  } catch (e) {
    if (mine === run) ui.fail(e);
  }
}
let timer: ReturnType<typeof setTimeout> | undefined;
let stale = true;
/** Hidden, it only remembers that it has to load. */
function refresh(ms: number) {
  stale = true;
  clearTimeout(timer);
  if (!props.visible || (tab.value !== "backlinks" && tab.value !== "outgoing")) return;
  timer = setTimeout(() => {
    stale = false;
    void load();
  }, ms);
}
watch(() => notes.changes, () => refresh(600));
watch([() => props.visible, tab], () => (stale || (tab.value === "backlinks" && !unlinked.value)) && refresh(0), { immediate: true });
onBeforeUnmount(() => {
  run++;
  clearTimeout(timer);
});

async function link(noteId: string, match: NoteMatch) {
  const source = openNoteDoc(noteId);
  try {
    await source.flush();
    const target = await notesLinkText(noteId, { type: "note", id: props.doc.id });
    const next = linkMention(source.body.value, match, target);
    if (next === null) return void ui.info(t("notes.shell.inspector.changedMeanwhile"));
    source.set(next, source);
    await source.flush();
  } catch (e) {
    ui.fail(e);
  } finally {
    source.release();
  }
}
const go = (line: number) => tabs.hooks.get(props.leafId)?.reveal?.({ line });
const targetIcon = (o: NoteOutgoing) => (!o.resolved ? FilePlus : o.resolved.item.type === "file" ? Paperclip : o.resolved.item.type === "folder" ? Folder : FileText);
const follow = (o: NoteOutgoing, e: MouseEvent) => meta.value && void openLink(meta.value.notebookId, props.doc.id, o.target, e.ctrlKey || e.metaKey ? { newTab: true } : {});

const WIDTH = "notes.inspectorWidth";
const clamp = (px: number) => Math.min(480, Math.max(200, px));
const width = ref(clamp(Number(localStorage.getItem(WIDTH)) || 264));
function setWidth(px: number) {
  width.value = clamp(px);
  localStorage.setItem(WIDTH, String(width.value));
}
function startResize(e: PointerEvent) {
  const el = e.currentTarget as HTMLElement;
  el.setPointerCapture(e.pointerId);
  const from = e.clientX + width.value;
  const move = (m: PointerEvent) => setWidth(from - m.clientX);
  el.addEventListener("pointermove", move);
  el.addEventListener("lostpointercapture", () => el.removeEventListener("pointermove", move), { once: true });
}
</script>
<template>
  <aside class="relative flex min-h-0 max-w-[55%] shrink-0 flex-col border-l border-line bg-panel" :class="compact && 'absolute! inset-y-0 right-0 z-20 max-w-[88%]! shadow-pop'" :style="{ width: compact ? '340px' : `${width}px` }" :aria-label="t('notes.shell.inspector.label')">
    <div ref="strip" role="tablist" class="flex shrink-0 border-b border-line px-1.5" :aria-label="t('notes.shell.inspector.label')" @keydown.right.prevent="step(1)" @keydown.left.prevent="step(-1)">
      <button
        v-for="x in choices"
        :key="x.id"
        type="button"
        role="tab"
        :aria-selected="tab === x.id"
        :tabindex="tab === x.id ? 0 : -1"
        :aria-label="t(`notes.shell.inspector.${x.id}`)"
        :title="t(`notes.shell.inspector.${x.id}`)"
        class="-mb-px grid h-[30px] flex-1 place-items-center border-b-2 focus-visible:-outline-offset-2"
        :class="tab === x.id ? 'border-accent text-text' : 'border-transparent text-muted hover:text-text'"
        @click="select(x.id)"
      >
        <component :is="x.icon" :size="15" :stroke-width="1.75" aria-hidden="true" />
      </button>
    </div>
    <div class="min-h-0 flex-1 overflow-y-auto py-2">
      <template v-if="tab === 'backlinks'">
        <h3 class="px-3 pb-1 text-xs font-semibold text-muted">{{ t("notes.shell.inspector.linked") }}</h3>
        <MatchList v-if="links?.backlinks.length" class="px-1.5" :groups="links.backlinks" :label="t('notes.shell.inspector.linked')" />
        <p v-else-if="links" class="px-3 text-muted">{{ t("notes.shell.inspector.noLinked") }}</p>
        <h3 class="px-3 pb-1 pt-4 text-xs font-semibold text-muted">{{ t("notes.shell.inspector.unlinked") }}</h3>
        <MatchList v-if="unlinked?.length" class="px-1.5" :groups="unlinked" :label="t('notes.shell.inspector.unlinked')">
          <template #default="{ noteId, match }">
            <button type="button" class="btn btn-quiet h-6! px-1.5! text-xs text-accent! opacity-0 focus-visible:opacity-100 group-hover/match:opacity-100" :aria-label="t('notes.shell.inspector.linkMention', { name: notes.noteById.get(noteId)?.name ?? '' })" @click="link(noteId, match)">{{ t("notes.shell.inspector.link") }}</button>
          </template>
        </MatchList>
        <p v-else-if="unlinked" class="px-3 text-muted">{{ t("notes.shell.inspector.noUnlinked") }}</p>
      </template>
      <template v-else-if="tab === 'outgoing'">
        <ul v-if="links?.outgoing.length" class="px-1.5" :aria-label="t('notes.shell.inspector.outgoing')">
          <li v-for="o in links.outgoing" :key="`${o.embed}${o.target}`">
            <button type="button" class="flex h-[26px] w-full items-center gap-1.5 rounded-sm px-1.5 text-left hover:bg-hover focus-visible:-outline-offset-2" :title="o.resolved ? o.resolved.path : t('notes.shell.inspector.unresolved')" @click="follow(o, $event)">
              <component :is="targetIcon(o)" :size="14" :stroke-width="1.75" class="shrink-0 text-faint" aria-hidden="true" />
              <span class="min-w-0 flex-1 truncate" :class="!o.resolved && 'text-muted'">{{ o.target }}</span>
              <span v-if="!o.resolved" class="shrink-0 text-2xs text-faint">{{ t("notes.shell.inspector.unresolved") }}</span>
              <span v-else-if="o.count > 1" class="text-xs tabular-nums text-faint">{{ o.count }}</span>
            </button>
          </li>
        </ul>
        <p v-else-if="links" class="px-3 text-muted">{{ t("notes.shell.inspector.noOutgoing") }}</p>
      </template>
      <OutlineList v-else-if="tab === 'outline'" :body="body" @go="go" />
      <template v-else-if="meta">
        <dl class="selectable grid grid-cols-[auto_minmax(0,1fr)] gap-x-3 gap-y-1.5 px-3">
          <dt class="text-muted">{{ t("notes.shell.inspector.path") }}</dt><dd class="[overflow-wrap:anywhere]">{{ meta.path }}</dd>
          <dt class="text-muted">{{ t("notes.shell.inspector.created") }}</dt><dd class="tabular-nums">{{ formatDate(meta.createdAt) }}</dd>
          <dt class="text-muted">{{ t("notes.shell.inspector.modified") }}</dt><dd class="tabular-nums">{{ formatDate(meta.updatedAt) }}</dd>
          <dt class="text-muted">{{ t("notes.shell.inspector.size") }}</dt><dd class="tabular-nums">{{ formatBytes(meta.size) }}</dd>
        </dl>
        <button type="button" class="btn mx-3 mt-3" @click="ui.open('noteHistory', { noteId: doc.id })"><History :size="14" aria-hidden="true" />{{ t("notes.shell.inspector.history") }}</button>
      </template>
    </div>
    <div
      role="separator"
      tabindex="0"
      aria-orientation="vertical"
      :aria-label="t('sidebar.resize')"
      :aria-valuenow="width"
      aria-valuemin="200"
      aria-valuemax="480"
      class="absolute inset-y-0 -left-[3px] z-10 w-[6px] cursor-col-resize hover:bg-accent/40 focus-visible:bg-accent/40"
      @pointerdown.prevent="startResize"
      @keydown.left.prevent="setWidth(width + 12)"
      @keydown.right.prevent="setWidth(width - 12)"
    />
  </aside>
</template>

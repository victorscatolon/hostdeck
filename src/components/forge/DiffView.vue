<script setup lang="ts">
import { Check, ExternalLink, MessageSquare } from "@lucide/vue";
import { computed, nextTick, ref, useTemplateRef, watch } from "vue";
import { useI18n } from "vue-i18n";
import IconButton from "@/components/ui/IconButton.vue";
import UiCheck from "@/components/ui/UiCheck.vue";
import UiError from "@/components/ui/UiError.vue";
import UiSpinner from "@/components/ui/UiSpinner.vue";
import type { PullAction } from "@/ipc/bindings/PullAction";
import type { PullRef } from "@/ipc/bindings/PullRef";
import type { PullThread } from "@/ipc/bindings/PullThread";
import { forgeDiff } from "@/ipc/commands";
import { copyText } from "@/lib/clipboard";
import { draftKey as keyOf, lineKey, lostDrafts, openThreadsOf, patchRows, placeThreads, readViewed, saveViewed, viewKey, type PatchLine } from "@/lib/forge/diff";
import { useLoad } from "@/lib/forge/load";
import { openWeb } from "@/lib/observe/explore-query";
import { useUi } from "@/stores/ui";
import CommentBox from "./CommentBox.vue";
import ThreadView from "./ThreadView.vue";

/** The changes, one file at a time. `headSha` is the last commit known by the pane. */
const props = defineProps<{ accountId: string; pull: PullRef; url: string; headSha: string; threads: PullThread[]; canResolve: boolean; act: (action: PullAction) => Promise<void> }>();
/** Texts being written, kept by the pane. */
const drafts = defineModel<Record<string, string>>("drafts", { required: true });
const { t } = useI18n();
const ui = useUi();
const { data, error, busy, load } = useLoad((connect, opId) => forgeDiff(props.accountId, props.pull, connect, opId));
void load();

const path = ref<string | null>(null);
const file = computed(() => data.value?.files.find((f) => f.path === path.value) ?? data.value?.files[0]);
const STEP = 1500;
const limit = ref(STEP);
const rows = computed(() => (file.value?.patch ? patchRows(file.value.patch) : []));
const placed = computed(() => (file.value ? placeThreads(file.value, rows.value, props.threads) : { byLine: new Map<string, PullThread[]>(), loose: [] }));
const body = useTemplateRef<HTMLElement>("body");
watch(() => file.value?.path, () => {
  limit.value = STEP;
  active.value = 0;
  body.value?.scrollTo({ top: 0 });
});

const pullKey = computed(() => [props.accountId, props.pull.project, props.pull.number].join("\n"));
const viewed = ref(new Set(readViewed()));
const isViewed = (f: NonNullable<typeof file.value>) => viewed.value.has(viewKey(pullKey.value, f));
const seen = computed({
  get: () => !!file.value && isViewed(file.value),
  set: (now: boolean) => {
    if (!file.value) return;
    viewed.value = new Set(saveViewed(viewKey(pullKey.value, file.value), now));
    if (now) path.value = data.value?.files.find((f) => !isViewed(f))?.path ?? file.value.path;
  },
});
const done = computed(() => data.value?.files.filter(isViewed).length ?? 0);

const draftKey = (line: PatchLine) => keyOf(file.value?.path ?? "", line);
const lost = computed(() => (file.value ? lostDrafts(drafts.value, file.value.path, rows.value, data.value?.files.map((f) => f.path) ?? []) : []));
const copy = (text: string) => void copyText(text).then(() => ui.toast("ok", t("forge.diff.copied")), ui.fail);
/** A line with a draft is always drawn. */
const drawn = computed(() => Math.max(limit.value, rows.value.findLastIndex((r) => r.kind !== "hunk" && isWriting(r)) + 1));

/** The lines are a single stop of Tab; the arrows walk through them. */
const active = ref(0);
const stop = computed(() => (rows.value[active.value]?.kind === "hunk" || active.value >= drawn.value ? rows.value.findIndex((r) => r.kind !== "hunk") : active.value));
function walk(e: KeyboardEvent) {
  const at = (e.target as HTMLElement).closest<HTMLElement>("[data-row]");
  if (!at || !["ArrowDown", "ArrowUp", "Home", "End"].includes(e.key)) return;
  e.preventDefault();
  const all = [...(body.value?.querySelectorAll<HTMLElement>("[data-row]") ?? [])];
  const now = all.indexOf(at);
  const next = e.key === "Home" ? 0 : e.key === "End" ? all.length - 1 : now + (e.key === "ArrowDown" ? 1 : -1);
  all[next]?.focus();
}
const isWriting = (line: PatchLine) => draftKey(line) in drafts.value;
async function write(line: PatchLine) {
  const key = draftKey(line);
  if (key in drafts.value) {
    // A text is never thrown away by the same click.
    if (!drafts.value[key].trim()) delete drafts.value[key];
    return;
  }
  drafts.value[key] = "";
  await nextTick();
  body.value?.querySelector<HTMLElement>(`[data-line="${lineKey(line)}"] textarea`)?.focus();
}
async function send(line: PatchLine, text: string) {
  const { value: diff } = data;
  const { value: at } = file;
  if (!diff || !at) return;
  const { baseSha, startSha, headSha } = diff;
  await props.act({ type: "commentLine", body: text, path: at.path, oldPath: at.oldPath, oldLine: line.old, newLine: line.now, baseSha, startSha, headSha });
}
const SIGNS = { same: "", added: "+", removed: "-" };
const label = (line: PatchLine) => t(line.now === null ? "forge.diff.commentOld" : "forge.diff.commentNew", { line: line.now ?? line.old });
</script>
<template>
  <UiError v-if="error && !data" :error="error" :on-retry="() => load()" />
  <p v-else-if="!data" role="status" class="flex items-center gap-2 p-4 text-muted"><UiSpinner />{{ t("common.loading") }}</p>
  <p v-else-if="!file" class="p-4 text-muted">{{ t("forge.diff.none") }}</p>
  <div v-else class="flex h-full min-h-0 flex-col @2xl:flex-row">
    <nav class="max-h-[30%] shrink-0 overflow-y-auto border-b border-line px-2 py-2 @2xl:max-h-none @2xl:w-72 @2xl:border-b-0 @2xl:border-r" :aria-label="t('forge.diff.files')">
      <p class="px-2 pb-1 text-xs text-muted">{{ t("forge.diff.progress", { done, total: data.files.length }) }}</p>
      <button v-for="f in data.files" :key="f.path" type="button" class="flex min-h-7 w-full items-center gap-2 rounded-sm px-2 text-left hover:bg-hover" :class="f === file && 'bg-accent-soft'" :aria-pressed="f === file" @click="path = f.path">
        <Check v-if="isViewed(f)" :size="12" class="shrink-0 text-accent" :aria-label="t('forge.diff.viewed')" />
        <span class="min-w-0 flex-1 truncate" :class="isViewed(f) && 'text-muted'">{{ f.path.split("/").at(-1) }}<span class="ml-1.5 text-xs text-faint">{{ f.path.split("/").slice(0, -1).join("/") }}</span></span>
        <span v-if="openThreadsOf(f, threads)" class="flex shrink-0 items-center gap-0.5 text-xs"><MessageSquare :size="12" aria-hidden="true" /><span class="sr-only">{{ t("forge.pull.comments") }}</span>{{ openThreadsOf(f, threads) }}</span>
        <span v-if="f.additions || f.deletions" class="shrink-0 text-xs tabular-nums"><span class="text-accent">+{{ f.additions }}</span> <span class="text-danger">-{{ f.deletions }}</span></span>
      </button>
      <p v-if="data.truncated" class="px-2 pt-2 text-xs text-muted">{{ t("forge.diff.truncated") }}</p>
    </nav>
    <section class="flex min-h-0 min-w-0 flex-1 flex-col" :aria-label="file.path">
      <header class="flex flex-wrap items-center gap-x-3 gap-y-1 border-b border-line px-3 py-1.5">
        <h2 class="selectable min-w-0 flex-1 font-mono text-xs [overflow-wrap:anywhere]"><template v-if="file.oldPath !== file.path">{{ file.oldPath }} → </template>{{ file.path }}</h2>
        <span v-if="file.change !== 'modified'" class="text-xs text-muted">{{ t(`forge.diff.${file.change}`) }}</span>
        <UiSpinner v-if="busy" :size="12" />
        <UiCheck v-model="seen" class="text-xs" :label="t('forge.diff.viewed')" />
        <IconButton :icon="ExternalLink" :size="14" :label="t('forge.openInBrowser')" @click="openWeb(url)" />
      </header>
      <p v-if="headSha && headSha !== data.headSha" role="status" class="flex items-center gap-3 border-b border-line bg-panel px-3 py-1.5 text-xs">{{ t("forge.diff.newCommits") }}<button type="button" class="btn" :disabled="busy" @click="load()">{{ t("forge.refresh") }}</button></p>
      <div ref="body" class="min-h-0 flex-1 overflow-y-auto">
        <div v-if="lost.length" role="status" class="flex flex-col gap-2 border-b border-line px-3 py-2">
          <p class="text-xs text-muted">{{ t("forge.diff.lost") }}</p>
          <article v-for="d in lost" :key="d.key" class="rounded-md border border-line bg-raised px-3 py-2">
            <p class="truncate font-mono text-xs text-muted">{{ d.path === file.path ? "" : `${d.path}: ` }}{{ d.line.trim() }}</p>
            <p class="selectable whitespace-pre-wrap [overflow-wrap:anywhere]">{{ d.text }}</p>
            <div class="mt-2 flex gap-2"><button type="button" class="btn" @click="copy(d.text)">{{ t("common.copy") }}</button><button type="button" class="btn" @click="delete drafts[d.key]">{{ t("forge.detail.discardConfirm") }}</button></div>
          </article>
        </div>
        <ul v-if="placed.loose.length" class="border-b border-line px-3 pb-1 pt-2">
          <li class="text-xs text-muted">{{ t("forge.diff.loose") }}</li>
          <ThreadView v-for="x in placed.loose" :key="x.id" v-model:draft="drafts[x.id]" :thread="x" :can-resolve="canResolve" :act="act" />
        </ul>
        <p v-if="!rows.length" class="p-4 text-muted">{{ t(file.patch === null ? "forge.diff.noPatch" : "forge.diff.empty") }}</p>
        <table v-else class="w-full table-fixed border-collapse font-mono text-xs">
          <colgroup><col class="w-11" /><col class="w-11" /><col /></colgroup>
          <tbody @keydown="walk">
            <template v-for="(r, i) in rows.slice(0, drawn)" :key="i">
              <tr v-if="r.kind === 'hunk'"><td colspan="3" class="border-y border-line bg-panel px-3 py-0.5 text-faint">{{ r.text }}</td></tr>
              <template v-else>
                <tr class="group align-top" :class="r.kind === 'added' ? 'bg-accent-soft' : r.kind === 'removed' && 'bg-danger-soft'">
                  <td class="no">{{ r.old }}</td>
                  <td class="no relative">{{ r.now }}<button type="button" class="absolute inset-0 grid place-items-center bg-accent text-on-accent opacity-0 focus-visible:opacity-100 group-hover:opacity-100" :aria-label="label(r)" :aria-expanded="isWriting(r)" :data-row="i" :tabindex="i === stop ? 0 : -1" @focus="active = i" @click="write(r)"><MessageSquare :size="12" aria-hidden="true" /></button></td>
                  <td class="code selectable"><span class="mr-2 inline-block w-2 select-none text-muted">{{ SIGNS[r.kind] }}</span>{{ r.text }}</td>
                </tr>
                <tr v-if="placed.byLine.has(lineKey(r)) || isWriting(r)">
                  <td colspan="3" class="border-y border-line bg-panel px-3 py-1 font-sans text-sm" :data-line="lineKey(r)">
                    <ul><ThreadView v-for="x in placed.byLine.get(lineKey(r))" :key="x.id" v-model:draft="drafts[x.id]" :thread="x" :can-resolve="canResolve" :act="act" /></ul>
                    <CommentBox v-if="isWriting(r)" v-model="drafts[draftKey(r)]" class="my-2" :label="label(r)" :button="t('forge.thread.comment')" :send="(text) => send(r, text)" @sent="delete drafts[draftKey(r)]"><button type="button" class="btn ml-auto" @click="delete drafts[draftKey(r)]">{{ t("common.cancel") }}</button></CommentBox>
                  </td>
                </tr>
              </template>
            </template>
          </tbody>
        </table>
        <button v-if="rows.length > drawn" type="button" class="btn m-3" @click="limit = drawn + STEP">{{ t("forge.pull.more") }}</button>
      </div>
    </section>
  </div>
</template>
<style scoped>
.no {
  padding: 1px 6px;
  text-align: right;
  color: var(--faint);
  user-select: none;
}
.code {
  padding: 1px 6px;
  white-space: pre-wrap;
  overflow-wrap: anywhere;
}
</style>

<script setup lang="ts">
import { ArrowRight, Pause, Play, RotateCw, X } from "@lucide/vue";
import { computed, ref } from "vue";
import { useI18n } from "vue-i18n";
import type { FileRef } from "@/ipc/bindings/FileRef";
import type { OverwritePolicy } from "@/ipc/bindings/OverwritePolicy";
import type { TransferInfo } from "@/ipc/bindings/TransferInfo";
import * as ipc from "@/ipc/commands";
import { formatBytes, formatDuration, formatNumber } from "@/lib/format";
import { sideName } from "@/lib/pane-info";
import { baseName } from "@/lib/paths";
import { isLive, useTransfers } from "@/stores/transfers";
import { useUi } from "@/stores/ui";
import IconButton from "./ui/IconButton.vue";
import UiCheck from "./ui/UiCheck.vue";
import UiProgress from "./ui/UiProgress.vue";

const transfers = useTransfers();
const ui = useUi();
const { t } = useI18n();
const applyAll = ref(false);
const MAX = 200;
// Conflicts first: they are the ones waiting for the user.
const shown = computed(() => {
  const rank = (x: TransferInfo) => (x.state === "conflict" ? 0 : x.state === "running" || x.state === "scanning" ? 1 : isLive(x) ? 2 : x.state === "failed" ? 3 : 4);
  return [...transfers.list].sort((a, b) => rank(a) - rank(b)).slice(0, MAX);
});
const place = (r: FileRef) => `${sideName(r.side)}:${r.path}`;
function detail(x: TransferInfo) {
  if (x.state === "failed" && x.error) return `${t(`errors.${x.error.code}.title`)}: ${x.error.message}`;
  const size = `${formatBytes(x.doneBytes)} / ${formatBytes(x.totalBytes)}`;
  const files = x.totalFiles > 1 ? ` · ${t("transfers.files", { done: formatNumber(x.doneFiles), total: formatNumber(x.totalFiles) })}` : "";
  if (x.state !== "running") return isLive(x) ? size + files : formatBytes(x.doneBytes) + files;
  const eta = x.etaSeconds !== null ? ` · ${t("transfers.eta", { time: formatDuration(x.etaSeconds * 1000) })}` : "";
  return `${size}${files} · ${formatBytes(x.bytesPerSecond)}/s${eta}`;
}
const POLICIES: OverwritePolicy[] = ["overwrite", "resume", "rename", "skip"];
</script>
<template>
  <section class="flex h-[230px] max-h-[45%] shrink-0 flex-col border-t border-line bg-bg" :aria-label="$t('transfers.title')">
    <header class="flex h-[32px] shrink-0 items-center gap-3 border-b border-line pl-3 pr-1">
      <h2 class="font-semibold">{{ $t("transfers.title") }}</h2>
      <UiCheck v-if="transfers.conflicts.length > 1" v-model="applyAll" class="text-xs" :label="$t('transfers.applyAll')" />
      <span class="flex-1" />
      <button type="button" class="btn btn-quiet h-6! text-muted" :disabled="transfers.list.length === transfers.live.length" @click="transfers.clearFinished">{{ $t("transfers.clear") }}</button>
      <IconButton :icon="X" :label="$t('common.close')" @click="ui.dockOpen = false" />
    </header>
    <ul v-if="shown.length" class="min-h-0 flex-1 overflow-y-auto">
      <li v-for="x in shown" :key="x.id" class="grid grid-cols-[minmax(0,1fr)_auto] items-center gap-x-4 border-b border-line px-3 py-1.5">
        <div class="min-w-0">
          <div class="flex items-center gap-2">
            <span class="truncate font-medium">{{ baseName(x.source.path) }}</span>
            <span class="shrink-0 text-xs" :class="x.state === 'failed' || x.state === 'conflict' ? 'font-semibold text-danger' : 'text-muted'">{{ $t(`transfers.state.${x.state}`) }}</span>
          </div>
          <div class="flex items-center gap-1.5 text-xs text-faint">
            <span class="truncate" :title="place(x.source)">{{ place(x.source) }}</span><ArrowRight :size="11" class="shrink-0" aria-hidden="true" /><span class="truncate" :title="place(x.target)">{{ place(x.target) }}</span>
          </div>
        </div>
        <div class="flex items-center gap-2">
          <template v-if="x.state === 'conflict'">
            <button v-for="p in POLICIES" :key="p" type="button" class="btn h-6! text-xs" @click="ipc.transferResolve(x.id, p, applyAll)">{{ $t(`transfers.policy.${p}`) }}</button>
          </template>
          <span v-else class="max-w-[420px] truncate text-right text-xs tabular-nums text-muted" :title="detail(x)">{{ detail(x) }}</span>
          <IconButton v-if="x.state === 'running' || x.state === 'queued'" :icon="Pause" :size="14" :label="$t('transfers.pause')" @click="ipc.transferPause(x.id)" />
          <IconButton v-if="x.state === 'paused'" :icon="Play" :size="14" :label="$t('transfers.resume')" @click="ipc.transferResume(x.id)" />
          <IconButton v-if="x.state === 'failed' || x.state === 'cancelled'" :icon="RotateCw" :size="14" :label="$t('common.retry')" @click="ipc.transferRetry(x.id)" />
          <IconButton v-if="isLive(x)" :icon="X" :size="14" :label="$t('common.cancel')" @click="ipc.transferCancel(x.id)" />
        </div>
        <UiProgress v-if="x.state === 'running' || x.state === 'paused' || x.state === 'scanning'" class="col-span-2 mt-1.5" :done="x.doneBytes" :total="x.state === 'scanning' ? null : x.totalBytes" :label="baseName(x.source.path)" />
      </li>
      <li v-if="transfers.list.length > MAX" class="px-3 py-2 text-xs text-muted">{{ $t("transfers.more", { n: formatNumber(transfers.list.length - MAX) }) }}</li>
    </ul>
    <p v-else class="p-4 text-muted">{{ $t("transfers.empty") }}</p>
  </section>
</template>

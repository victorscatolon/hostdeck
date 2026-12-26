<script setup lang="ts">
import { Download, ExternalLink, Eye, EyeOff, FileText, Link, Paperclip } from "@lucide/vue";
import { open, save, shownPath } from "@/lib/dialog";
import { openUrl } from "@tauri-apps/plugin-opener";
import { onBeforeUnmount, ref, shallowReactive } from "vue";
import { useI18n } from "vue-i18n";
import IconButton from "@/components/ui/IconButton.vue";
import UiSpinner from "@/components/ui/UiSpinner.vue";
import type { CardAttachment } from "@/ipc/bindings/CardAttachment";
import { boardAttach, boardAttachmentRead, boardAttachmentSave, opCancel } from "@/ipc/commands";
import { isImage, safeName } from "@/lib/boards/text";
import { isCode } from "@/lib/errors";
import { formatBytes, formatDate } from "@/lib/format";
import { newId } from "@/lib/layout";
import { useUi } from "@/stores/ui";

const files = defineModel<CardAttachment[]>({ required: true });
const props = defineProps<{ accountId: string; boardId: string; cardId: string }>();
const { t } = useI18n();
const ui = useUi();
const sending = ref(false);
/** Files being read or written. */
const busy = shallowReactive(new Set<string>());
const pictures = shallowReactive(new Map<string, string>());
const reading = new Set<string>();
/** Larger than this, a picture is only saved. */
const MAX_PICTURE = 15 * 1024 * 1024;
const canShow = (f: CardAttachment) => !f.link && isImage(f) && (f.size ?? 0) <= MAX_PICTURE;

async function attach() {
  try {
    const path = await open({ multiple: false, title: t("boards.card.attach") });
    if (!path) return;
    sending.value = true;
    files.value = [...files.value, await boardAttach(props.accountId, props.boardId, props.cardId, path)];
  } catch (e) {
    ui.fail(e);
  } finally {
    sending.value = false;
  }
}
async function work(file: CardAttachment, run: () => Promise<void>) {
  if (busy.has(file.id)) return;
  busy.add(file.id);
  try {
    await run();
  } catch (e) {
    if (!isCode(e, "cancelled")) ui.fail(e);
  } finally {
    busy.delete(file.id);
  }
}
const toDisk = (file: CardAttachment) =>
  work(file, async () => {
    const path = await save({ defaultPath: safeName(file.name) });
    if (!path) return;
    await boardAttachmentSave(props.accountId, props.boardId, props.cardId, file.id, path);
    ui.ok(t("boards.card.attachmentSaved"), shownPath(path));
  });
function hide(id: string) {
  const url = pictures.get(id);
  if (url) URL.revokeObjectURL(url);
  pictures.delete(id);
}
const show = (file: CardAttachment) =>
  work(file, async () => {
    const op = newId();
    reading.add(op);
    const data = await boardAttachmentRead(props.accountId, props.boardId, props.cardId, file.id, op);
    // Closed meanwhile.
    if (!reading.delete(op)) return;
    pictures.set(file.id, URL.createObjectURL(new Blob([data], { type: file.mime || "image/png" })));
  });
onBeforeUnmount(() => {
  for (const op of reading) void opCancel(op).catch(() => undefined);
  reading.clear();
  [...pictures.keys()].forEach(hide);
});
</script>
<template>
  <section class="mt-5" :aria-label="t('boards.card.attachments')">
    <header class="mb-1 flex items-center gap-1"><h3 class="font-semibold">{{ t("boards.card.attachments") }}</h3><UiSpinner v-if="sending" :size="13" /><IconButton v-else :icon="Paperclip" :size="13" :label="t('boards.card.attach')" @click="attach" /></header>
    <p v-if="!files.length" class="text-muted">{{ t("boards.card.noAttachments") }}</p>
    <ul>
      <li v-for="f in files" :key="f.id" class="py-0.5">
        <div class="flex items-center gap-2">
          <component :is="f.link ? Link : FileText" :size="14" class="shrink-0 text-muted" aria-hidden="true" />
          <span class="min-w-0 truncate">{{ f.name }}</span>
          <span class="shrink-0 text-xs text-muted">{{ [f.size === null ? "" : formatBytes(f.size), f.createdMs === null ? "" : formatDate(f.createdMs)].filter(Boolean).join(" · ") }}</span>
          <span class="flex-1" />
          <UiSpinner v-if="busy.has(f.id)" :size="13" />
          <IconButton v-if="f.link" :icon="ExternalLink" :size="13" :label="t('boards.card.attachmentOpen', { name: f.name })" @click="openUrl(f.link).catch(ui.fail)" />
          <template v-else>
            <IconButton v-if="canShow(f)" :icon="pictures.has(f.id) ? EyeOff : Eye" :size="13" :disabled="busy.has(f.id)" :label="t(pictures.has(f.id) ? 'boards.card.attachmentHide' : 'boards.card.attachmentShow', { name: f.name })" @click="pictures.has(f.id) ? hide(f.id) : show(f)" />
            <IconButton :icon="Download" :size="13" :disabled="busy.has(f.id)" :label="t('boards.card.attachmentSave', { name: f.name })" @click="toDisk(f)" />
          </template>
        </div>
        <img v-if="pictures.has(f.id)" :src="pictures.get(f.id)" :alt="f.name" class="mt-1 max-h-72 max-w-full rounded-md border border-line object-contain" />
      </li>
    </ul>
  </section>
</template>

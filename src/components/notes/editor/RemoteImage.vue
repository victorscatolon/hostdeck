<script setup lang="ts">
import { ExternalLink as Icon, ImageOff } from "@lucide/vue";
import { openExternal } from "@/lib/notes/markdown/open";
/** Images of the web are not loaded: whoever wrote the note would know it was opened. */
defineProps<{ url: string; alt: string; blocked?: boolean }>();
</script>
<template>
  <span class="md-placeholder">
    <ImageOff :size="16" class="shrink-0 text-faint" aria-hidden="true" />
    <span class="min-w-0 flex-1"><span v-if="alt" class="block truncate font-medium">{{ alt }}</span><span class="block truncate text-xs text-muted">{{ url }}</span></span>
    <button v-if="!blocked" type="button" class="btn" @click.stop="openExternal(url)"><Icon :size="13" aria-hidden="true" />{{ $t("notes.editor.openInBrowser") }}</button>
  </span>
</template>

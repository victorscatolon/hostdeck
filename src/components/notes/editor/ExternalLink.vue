<script setup lang="ts">
import { computed } from "vue";
import { openExternal } from "@/lib/notes/markdown/open";
/** Leaves the app, only after a click. A blocked one shows its address and does nothing. */
const props = defineProps<{ url: string; blocked?: boolean; title?: string }>();
const hint = computed(() => (props.title ? `${props.title}\n${props.url}` : props.url));
</script>
<template>
  <span v-if="blocked" class="md-blocked" :title="$t('notes.editor.blockedLink', { url })"><slot /></span>
  <a v-else role="link" tabindex="0" class="md-link md-external" :title="hint" @click.prevent.stop="openExternal(url)" @keydown.enter.prevent.stop="openExternal(url)"><slot /></a>
</template>

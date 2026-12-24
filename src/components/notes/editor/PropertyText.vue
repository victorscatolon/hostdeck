<script setup lang="ts">
import { computed } from "vue";
import { classifyUrl, splitTarget, targetLabel } from "@/lib/notes/markdown/links";
import ExternalLink from "./ExternalLink.vue";
import NoteLink from "./NoteLink.vue";
/** Text of a property, where a value may be a link. */
const props = defineProps<{ text: string }>();
const wiki = computed(() => /^\[\[([^[\]|]+)(?:\|([^[\]]+))?\]\]$/.exec(props.text.trim()));
const url = computed(() => (/^(https?:\/\/|mailto:)\S+$/i.test(props.text) ? classifyUrl(props.text) : null));
</script>
<template>
  <NoteLink v-if="wiki && splitTarget(wiki[1]).path" :target="wiki[1]">{{ wiki[2] || targetLabel(wiki[1]) }}</NoteLink>
  <ExternalLink v-else-if="url?.type === 'external'" :url="url.url">{{ text }}</ExternalLink>
  <template v-else>{{ text }}</template>
</template>

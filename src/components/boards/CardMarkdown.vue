<script setup lang="ts">
import { computed } from "vue";
import MarkdownView from "@/components/notes/editor/MarkdownView.vue";
import { readable } from "@/lib/boards/text";

/** Text of a card or of a comment, for reading. */
const props = defineProps<{ text: string }>();
const body = computed(() => readable(props.text));
</script>
<template><MarkdownView class="selectable" :body="body" :note-id="null" notebook-id="" compact /></template>

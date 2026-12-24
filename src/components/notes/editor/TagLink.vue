<script setup lang="ts">
import { searchTag } from "@/lib/notes/markdown/open";
defineProps<{ tag: string }>();
</script>
<template><a role="link" tabindex="0" class="md-tag" :title="$t('notes.editor.searchTag')" @click.prevent.stop="searchTag(tag)" @keydown.enter.prevent.stop="searchTag(tag)">#{{ tag }}</a></template>

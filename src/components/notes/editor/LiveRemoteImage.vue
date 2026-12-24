<script setup lang="ts">
import { computed } from "vue";
import { classifyUrl } from "@/lib/notes/markdown/links";
import RemoteImage from "./RemoteImage.vue";
const props = defineProps<{ url: string; alt: string }>();
const link = computed(() => classifyUrl(props.url));
</script>
<template><RemoteImage :url="'url' in link ? link.url : url" :alt="alt" :blocked="link.type !== 'external'" /></template>

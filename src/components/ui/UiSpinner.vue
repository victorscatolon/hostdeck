<script setup lang="ts">
import { LoaderCircle } from "@lucide/vue";
defineProps<{ size?: number }>();
</script>
<template><LoaderCircle class="spinner shrink-0" :size="size ?? 14" aria-hidden="true" /></template>

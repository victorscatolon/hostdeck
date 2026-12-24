<script setup lang="ts">
import type { PaneSpec } from "@/lib/layout";

defineProps<{ leafId: string; pane: Extract<PaneSpec, { kind: "note" }>; visible: boolean; active: boolean }>();
</script>
<template><div /></template>

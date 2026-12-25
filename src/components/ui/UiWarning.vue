<script setup lang="ts">
import { TriangleAlert } from "@lucide/vue";
/** Something to know before going on; it does not block. */
defineProps<{ title: string; body: string }>();
</script>
<template>
  <div class="flex items-start gap-2.5 rounded-md bg-danger-soft px-3 py-2.5" role="note">
    <TriangleAlert :size="16" class="mt-px shrink-0 text-danger" aria-hidden="true" />
    <div class="min-w-0">
      <p class="font-semibold">{{ title }}</p>
      <p class="mt-0.5 text-muted">{{ body }}</p>
    </div>
  </div>
</template>

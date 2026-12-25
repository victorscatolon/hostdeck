<script setup lang="ts">
import { Database, Server } from "@lucide/vue";
import { computed } from "vue";
import type { DbDriver } from "@/ipc/bindings/DbDriver";
import { BRANDS } from "@/lib/brand-icons";
import { dbBrand, onBrand, osBrand, osName } from "@/lib/brands";
import { vTip } from "@/lib/tooltip";

/** Tile with the logo of the host's system or of the database's engine. */
const props = withDefaults(defineProps<{ os?: string | null; driver?: DbDriver; size?: number }>(), { os: null, driver: undefined, size: 18 });
const brand = computed(() => {
  const id = props.driver ? dbBrand(props.driver) : osBrand(props.os);
  return id && BRANDS[id];
});
const title = computed(() => (props.driver ? brand.value?.title : osName(props.os)) ?? undefined);
// The MySQL logo includes its name: smaller, it cannot be read.
const glyph = computed(() => Math.round(props.size * (props.driver === "mysql" ? 0.86 : 0.64)));
</script>
<template>
  <span
    v-tip="title"
    class="tile inline-flex shrink-0 items-center justify-center"
    :class="!brand && 'bg-hover text-muted'"
    :style="{ width: `${size}px`, height: `${size}px`, borderRadius: `${Math.max(4, size * 0.24)}px`, ...(brand && { background: brand.color, color: onBrand(brand.color) }) }"
  >
    <svg v-if="brand" :width="glyph" :height="glyph" viewBox="0 0 24 24" fill="currentColor" aria-hidden="true"><path :d="brand.path" /></svg>
    <component :is="driver ? Database : Server" v-else :size="glyph" aria-hidden="true" />
    <span v-if="title" class="sr-only">{{ title }}</span>
  </span>
</template>
<style scoped>
/* Black and white logos would vanish into a background of the same colour. */
.tile {
  box-shadow: inset 0 0 0 1px color-mix(in srgb, var(--text) 14%, transparent);
}
</style>

<script setup lang="ts">
/** Shape and text tell the states apart, not just the colour. */
import { computed } from "vue";
import { useI18n } from "vue-i18n";
import type { ContainerItem } from "@/ipc/bindings/ContainerItem";
const props = defineProps<{ item: Pick<ContainerItem, "state" | "health">; /** Only the dot is seen. */ compact?: boolean }>();
const { t } = useI18n();
const bad = computed(() => props.item.state === "dead" || (props.item.state === "running" && props.item.health === "unhealthy"));
const moving = computed(() => props.item.state === "restarting" || props.item.state === "removing" || (props.item.state === "running" && props.item.health === "starting"));
const text = computed(() => {
  const { state, health } = props.item;
  return state === "running" && health && health !== "healthy" ? t(`containers.health.${health}`) : t(`containers.state.${state}`);
});
const title = computed(() => [t(`containers.state.${props.item.state}`), props.item.state === "running" && props.item.health && t(`containers.health.${props.item.health}`)].filter(Boolean).join(" · "));
</script>
<template>
  <span class="inline-flex min-w-0 items-center gap-2" :title="title">
    <span
      class="size-2 shrink-0 rounded-full"
      :class="moving ? 'spinner border-[1.5px] border-accent border-t-transparent' : bad ? 'bg-danger' : item.state === 'running' ? 'bg-accent' : item.state === 'paused' ? 'border-2 border-accent' : 'border-[1.5px] border-edge'"
      aria-hidden="true"
    />
    <span :class="compact ? 'sr-only' : ['truncate', bad ? 'text-danger' : 'text-muted']">{{ text }}</span>
  </span>
</template>

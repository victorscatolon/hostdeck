<script setup lang="ts">
import { SquareCheck, Square, TriangleAlert } from "@lucide/vue";
import { computed } from "vue";
import type { BaseValue } from "@/ipc/bindings/BaseValue";
import { parseLink, valueText } from "@/lib/notes/base/values";

/** A value as text and links. `open` asks to follow a link, `go` to open the item of the row. */
const props = defineProps<{ value: BaseValue; /** The value is the name of the item. */ self?: boolean }>();
const emit = defineEmits<{ open: [target: string, e: MouseEvent]; go: [e: MouseEvent]; browse: [url: string] }>();
const link = computed(() => (props.value.type === "link" ? parseLink(props.value.value) : null));
const web = computed(() => props.value.type === "text" && /^https?:\/\/\S+$/i.test(props.value.value));
</script>
<template>
  <button v-if="self" type="button" tabindex="-1" class="max-w-full truncate text-left font-medium hover:underline" @click.stop="emit('go', $event)">{{ valueText(value) }}</button>
  <button v-else-if="link" type="button" tabindex="-1" class="max-w-full truncate text-left text-accent hover:underline" @click.stop="emit('open', link.target, $event)">{{ link.label }}</button>
  <button v-else-if="web" type="button" tabindex="-1" class="max-w-full truncate text-left text-accent hover:underline" @click.stop="emit('browse', (value as { value: string }).value)">{{ valueText(value) }}</button>
  <component :is="value.value ? SquareCheck : Square" v-else-if="value.type === 'bool'" :size="15" class="shrink-0" :class="value.value ? 'text-accent' : 'text-faint'" role="img" :aria-label="$t(value.value ? 'notes.base.checked' : 'notes.base.unchecked')" />
  <span v-else-if="value.type === 'error'" class="flex min-w-0 items-center gap-1 text-danger" :title="value.value"><TriangleAlert :size="12" class="shrink-0" aria-hidden="true" /><span class="truncate">{{ value.value }}</span></span>
  <span v-else-if="value.type === 'list'" class="flex min-w-0 items-center gap-1 overflow-hidden">
    <span v-for="(v, i) in value.value" :key="i" class="shrink-0 rounded-sm bg-hover px-1.5 text-xs"><BaseCell :value="v" @open="(target, e) => emit('open', target, e)" @browse="emit('browse', $event)" /></span>
  </span>
  <span v-else class="truncate" :class="value.type !== 'text' && 'tabular-nums'">{{ valueText(value) }}</span>
</template>

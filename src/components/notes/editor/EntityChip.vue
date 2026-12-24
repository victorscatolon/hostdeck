<script setup lang="ts">
import { Database, Server } from "@lucide/vue";
import { computed } from "vue";
import EnvBadge from "@/components/EnvBadge.vue";
import { openEntity } from "@/lib/notes/markdown/open";
import { useEntities } from "@/stores/entities";
/** Host or database of the deck. It shows the current name; the one written stays for when it was deleted. */
const props = defineProps<{ kind: "host" | "database"; id: string; name?: string }>();
const entities = useEntities();
const found = computed(() => (props.kind === "host" ? entities.hostById.get(props.id) : entities.dbById.get(props.id)));
const env = computed(() => (props.kind === "host" ? entities.hostEnv(props.id) : entities.dbEnv(props.id)));
const open = () => openEntity(props.kind, props.id);
</script>
<template>
  <button v-if="found" type="button" class="md-chip" :title="$t(kind === 'host' ? 'notes.editor.openHost' : 'notes.editor.openDatabase', { name: found.name })" @click.stop="open">
    <component :is="kind === 'host' ? Server : Database" :size="12" aria-hidden="true" />{{ found.name }}<EnvBadge :env="env" />
  </button>
  <span v-else class="md-chip md-chip-missing" :title="$t('notes.editor.entityMissing')"><component :is="kind === 'host' ? Server : Database" :size="12" aria-hidden="true" /><slot>{{ name }}</slot></span>
</template>

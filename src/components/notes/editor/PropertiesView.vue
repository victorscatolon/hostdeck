<script setup lang="ts">
import { computed } from "vue";
import { useNoteContext } from "@/lib/notes/markdown/context";
import { innerYaml, Properties } from "@/lib/notes/markdown/properties";
import { useNotes } from "@/stores/notes";
import PropertyText from "./PropertyText.vue";
import TagLink from "./TagLink.vue";
/** Properties for reading. */
const props = defineProps<{ source: string }>();
const { notebookId } = useNoteContext();
const notes = useNotes();
const parsed = computed(() => Properties.parse(innerYaml(props.source)));
const list = computed(() => parsed.value?.list(notes.notebooks.find((n) => n.id === notebookId)?.propertyTypes) ?? []);
</script>
<template>
  <pre v-if="!parsed" class="md-code whitespace-pre-wrap">{{ source }}</pre>
  <dl v-else-if="list.length" class="md-properties">
    <template v-for="p in list" :key="p.name">
      <dt>{{ p.name }}</dt>
      <dd>
        <template v-if="Array.isArray(p.value)"><template v-for="(v, i) in p.value" :key="i"><TagLink v-if="p.kind === 'tags'" :tag="v.replace(/^#/, '')" /><span v-else class="md-pill"><PropertyText :text="v" /></span></template></template>
        <input v-else-if="p.kind === 'checkbox'" type="checkbox" class="md-check" :checked="p.value === true" disabled :aria-label="p.name" />
        <PropertyText v-else :text="p.value === null ? '' : String(p.value)" />
      </dd>
    </template>
  </dl>
</template>

<script setup lang="ts">
import { onMounted, ref, watch } from "vue";
import UiSpinner from "@/components/ui/UiSpinner.vue";
import { drawMermaid } from "@/lib/notes/markdown/mermaid";
import { usePrefs } from "@/stores/prefs";
const props = defineProps<{ code: string }>();
const prefs = usePrefs();
const box = ref<HTMLElement | null>(null);
const state = ref<"loading" | "ready" | "failed">("loading");
const failure = ref("");
let turn = 0;
async function draw() {
  const mine = ++turn;
  try {
    if (!box.value) return;
    await drawMermaid(props.code, box.value, prefs.dark);
    if (mine === turn) state.value = "ready";
  } catch (e) {
    if (mine !== turn) return;
    failure.value = e instanceof Error ? e.message : String(e);
    state.value = "failed";
  }
}
onMounted(draw);
watch(() => [props.code, prefs.dark, prefs.value.theme], draw, { flush: "post" });
</script>
<template>
  <div class="md-diagram">
    <p v-if="state === 'loading'" class="flex items-center gap-2 text-muted" role="status"><UiSpinner />{{ $t("notes.editor.drawing") }}</p>
    <div v-show="state === 'ready'" ref="box" role="img" :aria-label="$t('notes.editor.diagram')" />
    <div v-if="state === 'failed'" class="md-failure" role="note">
      <p>{{ $t("notes.editor.diagramError") }}</p>
      <pre class="whitespace-pre-wrap font-mono text-xs">{{ failure }}</pre>
      <pre class="mt-2 whitespace-pre-wrap font-mono text-xs text-muted">{{ code }}</pre>
    </div>
  </div>
</template>

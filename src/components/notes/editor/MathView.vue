<script lang="ts">
let engine: Promise<(typeof import("katex"))["default"]> | undefined;
const load = () => (engine ??= Promise.all([import("katex"), import("katex/dist/katex.min.css")]).then(([m]) => m.default));
</script>
<script setup lang="ts">
import { onMounted, ref, watch } from "vue";
const props = defineProps<{ tex: string; display?: boolean }>();
const box = ref<HTMLElement | null>(null);
const failure = ref("");
async function draw() {
  try {
    const katex = await load();
    if (!box.value) return;
    failure.value = "";
    // Builds elements, not HTML text. The limits hold a formula made to hang the app.
    katex.render(props.tex.trim(), box.value, { displayMode: props.display, throwOnError: true, trust: false, strict: "ignore", maxExpand: 500, maxSize: 30 });
  } catch (e) {
    box.value?.replaceChildren();
    failure.value = e instanceof Error ? e.message.replace(/^KaTeX parse error:\s*/, "") : String(e);
  }
}
onMounted(draw);
watch(() => [props.tex, props.display], draw);
</script>
<template>
  <span :class="display ? 'md-math-block' : 'md-math'">
    <span ref="box" />
    <span v-if="failure" class="md-failure" role="note"><code>{{ tex.trim() }}</code> {{ $t("notes.editor.mathError", { message: failure }) }}</span>
  </span>
</template>

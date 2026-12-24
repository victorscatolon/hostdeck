<script setup lang="ts">
import { classHighlighter, highlightTree } from "@lezer/highlight";
import { shallowRef, watch } from "vue";
import { useNoteContext } from "@/lib/notes/markdown/context";
import { codeLanguage } from "@/lib/notes/markdown/languages";
import CodeTools from "./CodeTools.vue";

const props = defineProps<{ code: string; info: string }>();
const { compact } = useNoteContext();
const pieces = shallowRef<{ text: string; cls: string }[]>([]);
/** Colouring more than this delays the page for little gain. */
const LIMIT = 100_000;

watch(
  () => [props.code, props.info] as const,
  async ([code, info]) => {
    pieces.value = [{ text: code, cls: "" }];
    const language = code.length < LIMIT ? codeLanguage(info) : null;
    if (!language) return;
    const support = await language.load().catch(() => null);
    if (!support || code !== props.code) return;
    const out: { text: string; cls: string }[] = [];
    let at = 0;
    highlightTree(support.language.parser.parse(code), classHighlighter, (a, b, cls) => {
      if (a > at) out.push({ text: code.slice(at, a), cls: "" });
      out.push({ text: code.slice(a, b), cls });
      at = b;
    });
    if (at < code.length) out.push({ text: code.slice(at), cls: "" });
    pieces.value = out;
  },
  { immediate: true },
);
</script>
<template>
  <div class="md-code">
    <CodeTools v-if="!compact" :info="info" :code="() => code" />
    <pre><code><span v-for="(p, i) in pieces" :key="i" :class="p.cls || undefined">{{ p.text }}</span></code></pre>
  </div>
</template>

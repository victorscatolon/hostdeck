<script setup lang="ts">
import { ChevronRight, CornerDownRight } from "@lucide/vue";
import { ref } from "vue";
import { useI18n } from "vue-i18n";
import type { ApiResult } from "@/ipc/bindings/ApiResult";
import type { ApiScriptError } from "@/ipc/bindings/ApiScriptError";
import type { ApiSent } from "@/ipc/bindings/ApiSent";
const props = defineProps<{ result: ApiResult; /** Name of the request, to know which errors are in its own scripts. */ name: string }>();
const emit = defineEmits<{ goTo: [error: ApiScriptError] }>();
const { t, locale } = useI18n();
const time = (ms: number) => new Date(ms).toLocaleTimeString(locale.value, { hour12: false }) + `.${String(ms % 1000).padStart(3, "0")}`;
const open = ref(new Set<string>(["sent"]));
const toggle = (key: string) => (open.value.has(key) ? open.value.delete(key) : open.value.add(key));
const own = (e: ApiScriptError) => e.line !== null && e.origin === props.name;
const requestText = (s: ApiSent) => [`${s.method} ${s.url}`, ...s.headers.map((h) => `${h.name}: ${h.value}`), ...(s.body ? ["", s.body] : [])].join("\n");
</script>
<template>
  <div class="selectable pb-3 font-mono text-xs">
    <div v-for="(e, i) in result.scriptErrors" :key="`e${i}`" class="border-b border-line bg-danger-soft px-3 py-1.5">
      <p class="whitespace-pre-wrap text-danger [overflow-wrap:anywhere]">{{ e.message }}</p>
      <p class="mt-0.5 flex items-center gap-2 font-sans text-muted">{{ e.origin === "collection" ? t("api.pane.scripts.ofCollection") : e.origin }} · {{ t(`api.pane.scripts.${e.stage}`) }}<button v-if="own(e)" type="button" class="flex items-center gap-1 text-text underline underline-offset-2" @click="emit('goTo', e)"><CornerDownRight :size="11" aria-hidden="true" />{{ t("api.pane.console.goTo", { line: e.line }) }}</button><span v-else-if="e.line !== null">{{ t("api.pane.console.line", { line: e.line }) }}</span></p>
    </div>
    <div v-for="r in [...(result.sent.url && (result.response || result.failure) ? [{ key: 'sent', at: null, sent: result.sent, status: result.response?.status ?? null, script: false }] : [])]" :key="r.key" class="border-b border-line">
      <button type="button" class="flex w-full items-center gap-1.5 px-3 py-1.5 text-left hover:bg-hover focus-visible:-outline-offset-2" :aria-expanded="open.has(r.key)" @click="toggle(r.key)"><ChevronRight :size="11" class="shrink-0 transition-transform" :class="open.has(r.key) && 'rotate-90'" aria-hidden="true" /><span class="min-w-0 truncate"><span class="font-semibold">{{ r.sent.method }}</span> {{ r.sent.url }}</span><span class="ml-auto shrink-0 text-muted">{{ r.status }}</span></button>
      <pre v-if="open.has(r.key)" class="whitespace-pre-wrap px-7 pb-2 text-muted [overflow-wrap:anywhere]">{{ requestText(r.sent) }}</pre>
    </div>
    <div v-for="(l, i) in result.logs" :key="i" class="border-b border-line px-3 py-1.5" :class="l.level === 'error' ? 'text-danger' : l.level === 'warn' ? 'text-prod' : l.level === 'debug' ? 'text-muted' : ''">
      <template v-if="l.request">
        <button type="button" class="flex w-full items-center gap-1.5 text-left hover:bg-hover" :aria-expanded="open.has(`l${i}`)" @click="toggle(`l${i}`)"><ChevronRight :size="11" class="shrink-0 transition-transform" :class="open.has(`l${i}`) && 'rotate-90'" aria-hidden="true" /><span class="shrink-0 font-sans text-muted">{{ t("api.pane.console.byScript") }}</span><span class="min-w-0 truncate"><span class="font-semibold">{{ l.request.method }}</span> {{ l.request.url }}</span><span class="ml-auto shrink-0 text-muted">{{ l.status }}</span></button>
        <pre v-if="open.has(`l${i}`)" class="whitespace-pre-wrap px-4 pt-1 text-muted [overflow-wrap:anywhere]">{{ requestText(l.request) }}</pre>
      </template>
      <div v-else class="flex gap-3"><span class="min-w-0 flex-1 whitespace-pre-wrap [overflow-wrap:anywhere]"><span v-if="l.level === 'error' || l.level === 'warn'" class="sr-only">{{ l.level }}: </span>{{ l.text }}</span><time class="shrink-0 text-faint">{{ time(l.at) }}</time></div>
    </div>
    <p v-if="!result.logs.length && !result.scriptErrors.length" class="px-3 py-2 font-sans text-muted">{{ t("api.pane.console.empty") }}</p>
  </div>
</template>

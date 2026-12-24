<script setup lang="ts">
import { Check } from "@lucide/vue";
import { computed, onMounted, ref } from "vue";
import { useI18n } from "vue-i18n";
import { TERMINAL_THEMES, terminalTheme, themeName } from "@/lib/terminal-themes";
import { usePrefs } from "@/stores/prefs";
import { useUi } from "@/stores/ui";

const { t } = useI18n();
const prefs = usePrefs();
const ui = useUi();
const list = ref<HTMLElement | null>(null);
const themes = computed(() => TERMINAL_THEMES.map((id) => ({ id, name: themeName(id), colors: terminalTheme(id, prefs.theme) })));
const current = computed(() => (TERMINAL_THEMES.includes(prefs.value.terminalTheme) ? prefs.value.terminalTheme : "hostdeck"));
const use = (id: string) => void prefs.update({ terminalTheme: id }).catch(ui.fail);
onMounted(() => list.value?.querySelector('[aria-checked="true"]')?.scrollIntoView({ block: "nearest" }));
function onKey(e: KeyboardEvent, at: number) {
  const step = e.key === "ArrowDown" ? 1 : e.key === "ArrowUp" ? -1 : 0;
  if (!step) return;
  e.preventDefault();
  const next = (at + step + themes.value.length) % themes.value.length;
  use(themes.value[next].id);
  (list.value?.children[next] as HTMLElement | undefined)?.focus();
}
</script>
<template>
  <div class="flex h-full flex-col">
    <p class="px-3 pb-1.5 pt-2.5 text-xs text-muted">{{ t("terminal.themeHint") }}</p>
    <div ref="list" role="radiogroup" class="min-h-0 flex-1 overflow-y-auto px-1.5 pb-2" :aria-label="t('terminal.themes')">
      <button
        v-for="(x, i) in themes"
        :key="x.id"
        type="button"
        role="radio"
        :aria-checked="x.id === current"
        :tabindex="x.id === current ? 0 : -1"
        class="flex w-full items-center gap-3 rounded-md p-1.5 text-left hover:bg-hover focus-visible:-outline-offset-2"
        :class="x.id === current && 'bg-accent-soft'"
        @click="use(x.id)"
        @keydown="onKey($event, i)"
      >
        <span class="flex h-11 w-[68px] shrink-0 flex-col justify-center gap-[5px] rounded-md border border-line px-2" :style="{ background: x.colors.background }" aria-hidden="true">
          <span class="flex gap-1"><i class="bar w-5" :style="{ background: x.colors.green }" /><i class="bar w-3" :style="{ background: x.colors.foreground }" /></span>
          <span class="flex gap-1"><i class="bar w-3" :style="{ background: x.colors.blue }" /><i class="bar w-4" :style="{ background: x.colors.magenta }" /><i class="bar w-2" :style="{ background: x.colors.yellow }" /></span>
          <span class="flex gap-1"><i class="bar w-2" :style="{ background: x.colors.red }" /><i class="bar w-6" :style="{ background: x.colors.cyan }" /></span>
        </span>
        <span class="min-w-0 flex-1">
          <span class="block truncate font-medium">{{ x.name }}</span>
          <span v-if="x.id === current" class="block text-xs text-muted">{{ t("terminal.themeCurrent") }}</span>
        </span>
        <Check v-if="x.id === current" :size="14" class="shrink-0 text-accent" aria-hidden="true" />
      </button>
    </div>
  </div>
</template>
<style scoped>
.bar {
  height: 3px;
  border-radius: 2px;
}
</style>

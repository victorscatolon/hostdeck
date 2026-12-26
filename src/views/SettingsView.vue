<script setup lang="ts">
import { open } from "@/lib/dialog";
import { RotateCcw } from "@lucide/vue";
import { computed, reactive, ref } from "vue";
import { useI18n } from "vue-i18n";
import AboutSection from "@/components/AboutSection.vue";
import IconButton from "@/components/ui/IconButton.vue";
import UiError from "@/components/ui/UiError.vue";
import UiField from "@/components/ui/UiField.vue";
import UiSelect from "@/components/ui/UiSelect.vue";
import UiSwitch from "@/components/ui/UiSwitch.vue";
import ViewPage from "@/components/ViewPage.vue";
import type { Preferences } from "@/ipc/bindings/Preferences";
import { apiHistoryClear, vaultChangePassword } from "@/ipc/commands";
import { APP_THEMES } from "@/lib/app-themes";
import { comboFromEvent, displayCombo, isValidCombo } from "@/lib/combo";
import { NOTE_SIZE } from "@/lib/notes/text-size";
import { compact, isAndroid } from "@/lib/platform";
import { TERMINAL_THEMES, terminalTheme, themeName } from "@/lib/terminal-themes";
import { useSubmit } from "@/lib/use-form";
import { ACTIONS, defaultCombo, useKeymap, type ActionId } from "@/stores/keymap";
import { usePrefs } from "@/stores/prefs";
import { useTabs } from "@/stores/tabs";
import { useUi } from "@/stores/ui";
import { useVault } from "@/stores/vault";
const { t } = useI18n();
const prefs = usePrefs();
const keymap = useKeymap();
const vault = useVault();
const ui = useUi();
const tabs = useTabs();
const p = computed(() => prefs.value);
const set = (patch: Partial<Preferences>) => prefs.update(patch).catch(ui.fail);

const locales = [{ value: "pt-BR", label: "Português (Brasil)" }, { value: "en", label: "English" }];
const themes = computed(() => [...["system", "light", "dark"].map((v) => ({ value: v, label: t(`settings.theme.${v}`) })), ...APP_THEMES.map((v) => ({ value: v.id, label: v.name }))]);
const termThemes = computed(() => TERMINAL_THEMES.map((v) => ({ value: v, label: themeName(v) })));
const swatch = computed(() => terminalTheme(p.value.terminalTheme, prefs.theme));
type NumKey = { [K in keyof Preferences]: Preferences[K] extends number ? K : never }[keyof Preferences];
const LIMITS: Record<NumKey, [number, number]> = { terminalFontSize: [8, 32], notesFontSize: [NOTE_SIZE.min, NOTE_SIZE.max], terminalScrollback: [0, 200000], terminalNotifySeconds: [0, 3600], transferParallelism: [1, 16], lockAfterMinutes: [0, 1440], clearClipboardSeconds: [0, 600], syncIntervalMinutes: [0, 1440], queryPageSize: [50, 10000] };
/** Saves on leaving the field, already within the limits. */
function setNumber(key: NumKey, e: Event) {
  const input = e.target as HTMLInputElement;
  const [min, max] = LIMITS[key];
  const n = Number(input.value);
  const value = Number.isFinite(n) && input.value !== "" ? Math.min(max, Math.max(min, key === "terminalFontSize" || key === "notesFontSize" ? n : Math.round(n))) : p.value[key];
  input.value = String(value);
  if (value !== p.value[key]) void set({ [key]: value });
}
const text = (e: Event) => (e.target as HTMLInputElement).value.trim();
async function pickEditor() {
  const path = await open({ multiple: false, title: t("settings.externalEditor") });
  if (path) await set({ externalEditor: path });
}

async function clearApiHistory() {
  if (!(await ui.confirm({ title: t("settings.apiHistoryClearTitle"), body: t("common.cannotUndo"), confirmLabel: t("settings.apiHistoryClear"), danger: true }))) return;
  try {
    await apiHistoryClear(null);
    ui.ok(t("settings.apiHistoryCleared"));
  } catch (e) {
    ui.fail(e);
  }
}

const keychainHint = computed(() => {
  const available = vault.status?.keychainAvailable;
  if (isAndroid) return t(available ? "device.biometricsHint" : "device.biometricsMissing");
  return t(available ? "settings.keychainHint" : "settings.keychainMissing");
});

const pass = reactive({ current: "", next: "", repeat: "" });
const { busy, error, submit } = useSubmit();
const passOk = computed(() => pass.current !== "" && pass.next.length >= 10 && pass.next === pass.repeat);
const changePassword = () => passOk.value && submit(async () => {
  await vaultChangePassword(pass.current, pass.next);
  pass.current = pass.next = pass.repeat = "";
  ui.ok(t("settings.passwordChanged"));
});

const recording = ref<ActionId | null>(null);
function record(e: KeyboardEvent, action: ActionId) {
  if (recording.value !== action) return;
  if (e.key === "Tab") return void (recording.value = null);
  e.preventDefault();
  e.stopPropagation();
  if (e.key === "Escape") return void (recording.value = null);
  if (e.key === "Backspace" || e.key === "Delete") {
    recording.value = null;
    return void keymap.assign(action, "").catch(ui.fail);
  }
  const combo = comboFromEvent(e);
  if (!combo || !isValidCombo(combo)) return;
  recording.value = null;
  keymap.assign(action, combo).catch(ui.fail);
}
const recordingGlobal = ref(false);
/** Works outside the app, so a plain key or Shift+key would take typing away from the other programs. */
function recordGlobal(e: KeyboardEvent) {
  if (!recordingGlobal.value) return;
  if (e.key === "Tab") return void (recordingGlobal.value = false);
  e.preventDefault();
  e.stopPropagation();
  const combo = e.key === "Backspace" || e.key === "Delete" ? "" : comboFromEvent(e);
  if (e.key !== "Escape") {
    if (combo === null || (combo && !isValidCombo(combo))) return;
    void set({ globalShortcut: combo });
  }
  recordingGlobal.value = false;
}
const SECTIONS = ["general", "terminal", "files", "databases", "apis", "notes", "security", "shortcuts", "about"] as const;
const page = ref<HTMLElement | null>(null);
const section = ref<(typeof SECTIONS)[number]>("general");
const at = (s: string) => page.value?.querySelector<HTMLElement>(`#set-${s}`);
/** The last sections never reach the top: the one that was clicked stays marked. */
let jumped = false;
function jump(s: (typeof SECTIONS)[number]) {
  const box = at(s)?.closest(".overflow-y-auto");
  const before = box?.scrollTop;
  at(s)?.scrollIntoView({ block: "start" });
  jumped = box?.scrollTop !== before;
  section.value = s;
}
function follow(e: Event) {
  if (jumped) return void (jumped = false);
  const box = e.target as HTMLElement;
  const { top } = box.getBoundingClientRect();
  section.value = box.scrollTop + box.clientHeight >= box.scrollHeight - 2 ? SECTIONS[SECTIONS.length - 1] : (SECTIONS.findLast((s) => (at(s)?.getBoundingClientRect().top ?? Infinity) <= top + 60) ?? "general");
}
</script>
<template>
  <div ref="page" class="flex h-full" @scroll.capture="follow">
    <nav v-if="!compact" class="w-44 shrink-0 border-r border-line bg-panel px-2 py-3" :aria-label="t('settings.sections')"><button v-for="s in SECTIONS" :key="s" type="button" class="block h-7 w-full rounded-sm px-2 text-left focus-visible:-outline-offset-2" :class="s === section ? 'bg-accent-soft font-medium' : 'text-muted hover:bg-hover hover:text-text'" :aria-current="s === section ? 'true' : undefined" @click="jump(s)">{{ t(`settings.${s}`) }}</button></nav>
    <ViewPage class="min-w-0 flex-1" :title="t('nav.settings')" layout="text">
      <section id="set-general" class="group-set">
        <h2>{{ t("settings.general") }}</h2>
        <div class="grid grid-cols-1 gap-4 sm:grid-cols-2">
          <UiField v-slot="{ id }" :label="t('settings.language')"><UiSelect :id="id" :model-value="p.locale" :options="locales" @update:model-value="set({ locale: $event })" /></UiField>
          <UiField v-slot="{ id }" :label="t('settings.themeLabel')"><UiSelect :id="id" :model-value="p.theme" :options="themes" @update:model-value="set({ theme: $event })" /></UiField>
        </div>
        <UiSwitch v-if="!isAndroid" :model-value="p.gpuAcceleration" :label="t('settings.gpu')" :hint="t('settings.gpuHint')" @update:model-value="set({ gpuAcceleration: $event })" />
        <UiSwitch :model-value="p.restoreSession" :label="t('settings.restoreSession')" :hint="t('settings.restoreSessionHint')" @update:model-value="set({ restoreSession: $event })" />
        <UiSwitch v-if="!compact" :model-value="p.verticalTabs" :label="t('settings.verticalTabs')" @update:model-value="set({ verticalTabs: $event })" />
        <UiSwitch :model-value="p.deckMetrics" :label="t('settings.deckMetrics')" :hint="t('settings.deckMetricsHint')" @update:model-value="set({ deckMetrics: $event })" />
        <UiSwitch :model-value="p.systemNotifications" :label="t('notices.system')" :hint="t('notices.systemHint')" @update:model-value="set({ systemNotifications: $event })" />
        <UiSwitch :model-value="p.notificationTitles" :disabled="!p.systemNotifications" :label="t('notices.titles')" :hint="t('notices.titlesHint')" @update:model-value="set({ notificationTitles: $event })" />
      </section>
      <section id="set-terminal" class="group-set">
        <h2>{{ t("settings.terminal") }}</h2>
        <div class="grid grid-cols-1 gap-4 sm:grid-cols-2">
          <UiField v-slot="{ id }" :label="t('settings.font')" :hint="t('settings.fontHint')"><input :id="id" :value="p.terminalFontFamily" type="text" class="field" spellcheck="false" @change="text($event) && set({ terminalFontFamily: text($event) })" /></UiField>
          <UiField v-slot="{ id }" :label="t('settings.fontSize')"><input :id="id" :value="p.terminalFontSize" type="number" min="8" max="32" step="0.5" class="field" @change="setNumber('terminalFontSize', $event)" /></UiField>
          <UiField v-slot="{ id }" :label="t('settings.themeLabel')"><UiSelect :id="id" :model-value="p.terminalTheme" :options="termThemes" @update:model-value="set({ terminalTheme: $event })" /></UiField>
          <UiField v-slot="{ id }" :label="t('settings.scrollback')"><input :id="id" :value="p.terminalScrollback" type="number" min="0" max="200000" step="1000" class="field" @change="setNumber('terminalScrollback', $event)" /></UiField>
        </div>
        <pre class="overflow-hidden rounded-md border border-line px-3 py-2.5" aria-hidden="true" :style="{ background: swatch.background, color: swatch.foreground, fontFamily: `'${p.terminalFontFamily}', 'JetBrains Mono', monospace`, fontSize: `${p.terminalFontSize}px`, lineHeight: 1.35 }"><span :style="{ color: swatch.green }">deploy@web-01</span>:<span :style="{ color: swatch.blue }">~/app</span>$ systemctl status nginx
<span :style="{ color: swatch.green }">●</span> nginx.service <span :style="{ color: swatch.brightBlack }">active (running)</span>  <span :style="{ color: swatch.yellow }">warn</span> <span :style="{ color: swatch.red }">error</span></pre>
        <UiSwitch :model-value="p.terminalHistory" :label="t('settings.terminalHistory')" :hint="t('settings.terminalHistoryHint')" @update:model-value="set({ terminalHistory: $event })" />
        <UiSwitch :model-value="p.terminalBlocks" :label="t('settings.terminalBlocks')" :hint="t('settings.terminalBlocksHint')" @update:model-value="set({ terminalBlocks: $event })" />
        <UiSwitch :model-value="p.terminalInput" :disabled="!p.terminalBlocks" :label="t('settings.terminalInput')" :hint="t('settings.terminalInputHint')" @update:model-value="set({ terminalInput: $event })" />
        <UiField v-slot="{ id }" class="max-w-64" :label="t('settings.terminalNotify')" :hint="t('settings.zeroOff')"><input :id="id" :value="p.terminalNotifySeconds" type="number" min="0" max="3600" class="field" @change="setNumber('terminalNotifySeconds', $event)" /></UiField>
        <button type="button" class="btn self-start" @click="tabs.openSingleton('terminals')">{{ t("settings.profiles") }}</button>
      </section>
      <section id="set-files" class="group-set">
        <h2>{{ t("settings.files") }}</h2>
        <UiField v-slot="{ id }" class="max-w-64" :label="t('settings.parallel')"><input :id="id" :value="p.transferParallelism" type="number" min="1" max="16" class="field" @change="setNumber('transferParallelism', $event)" /></UiField>
        <UiField v-if="!isAndroid" v-slot="{ id }" :label="t('settings.externalEditor')" optional :hint="t('settings.externalEditorHint')"><div class="flex gap-2"><input :id="id" :value="p.externalEditor ?? ''" type="text" class="field font-mono text-xs" spellcheck="false" @change="set({ externalEditor: text($event) || null })" /><button type="button" class="btn" @click="pickEditor">{{ t("common.browse") }}</button></div></UiField>
      </section>
      <section id="set-databases" class="group-set"><h2>{{ t("settings.databases") }}</h2><UiField v-slot="{ id }" class="max-w-64" :label="t('settings.pageSize')" :hint="t('settings.pageSizeHint')"><input :id="id" :value="p.queryPageSize" type="number" min="50" max="10000" step="50" class="field" @change="setNumber('queryPageSize', $event)" /></UiField></section>
      <section id="set-apis" class="group-set">
        <h2>{{ t("settings.apis") }}</h2>
        <UiSwitch :model-value="p.apiHistory" :label="t('settings.apiHistory')" :hint="t('settings.apiHistoryHint')" @update:model-value="set({ apiHistory: $event })" />
        <button type="button" class="btn self-start" @click="clearApiHistory">{{ t("settings.apiHistoryClear") }}</button>
      </section>
      <section id="set-notes" class="group-set">
        <h2>{{ t("settings.notes") }}</h2>
        <div class="grid grid-cols-1 gap-4 sm:grid-cols-2">
          <UiField v-slot="{ id, describedby }" :label="t('settings.font')" :hint="t('settings.notesFontHint')"><input :id="id" :value="p.notesFontFamily" type="text" class="field" spellcheck="false" placeholder="IBM Plex Sans" :aria-describedby="describedby" @change="set({ notesFontFamily: text($event) })" /></UiField>
          <UiField v-slot="{ id, describedby }" :label="t('settings.fontSize')" :hint="t('settings.notesFontSizeHint', { smaller: displayCombo('Mod+-'), larger: displayCombo('Mod+=') })"><input :id="id" :value="p.notesFontSize" type="number" :min="NOTE_SIZE.min" :max="NOTE_SIZE.max" step="1" class="field" :aria-describedby="describedby" @change="setNumber('notesFontSize', $event)" /></UiField>
        </div>
        <p class="overflow-hidden rounded-md border border-line px-3 py-2.5" aria-hidden="true" :style="{ fontFamily: 'var(--note-font)', fontSize: 'var(--note-size)', lineHeight: 1.6 }">{{ t("settings.notesSample") }}</p>
      </section>
      <section id="set-security" class="group-set">
        <h2>{{ t("settings.security") }}</h2>
        <div class="grid grid-cols-1 gap-4 sm:grid-cols-2">
          <UiField v-slot="{ id }" :label="t('settings.lockAfter')" :hint="t('settings.zeroOff')"><input :id="id" :value="p.lockAfterMinutes" type="number" min="0" max="1440" class="field" @change="setNumber('lockAfterMinutes', $event)" /></UiField>
          <UiField v-slot="{ id }" :label="t('settings.clearClipboard')" :hint="t('settings.zeroOff')"><input :id="id" :value="p.clearClipboardSeconds" type="number" min="0" max="600" class="field" @change="setNumber('clearClipboardSeconds', $event)" /></UiField>
          <UiField v-slot="{ id }" :label="t('settings.syncInterval')" :hint="t('settings.zeroOff')"><input :id="id" :value="p.syncIntervalMinutes" type="number" min="0" max="1440" class="field" @change="setNumber('syncIntervalMinutes', $event)" /></UiField>
        </div>
        <UiSwitch :model-value="vault.status?.keychainEnabled ?? false" :disabled="!vault.status?.keychainAvailable" :label="t(isAndroid ? 'device.biometrics' : 'settings.keychain')" :hint="keychainHint" @update:model-value="vault.setKeychain($event).catch(ui.fail)" />
        <form class="border-t border-line pt-4" @submit.prevent="changePassword">
          <h3 class="mb-2 font-medium">{{ t("settings.changePassword") }}</h3>
          <div class="grid grid-cols-1 gap-3 sm:grid-cols-3">
            <UiField v-slot="{ id }" :label="t('settings.currentPassword')"><input :id="id" v-model="pass.current" type="password" class="field" autocomplete="current-password" /></UiField>
            <UiField v-slot="{ id }" :label="t('vault.newPassword')" :error="pass.next && pass.next.length < 10 ? t('vault.tooShort', { n: 10 }) : null"><input :id="id" v-model="pass.next" type="password" class="field" autocomplete="new-password" /></UiField>
            <UiField v-slot="{ id }" :label="t('vault.repeat')" :error="pass.repeat && pass.repeat !== pass.next ? t('vault.mismatch') : null"><input :id="id" v-model="pass.repeat" type="password" class="field" autocomplete="new-password" /></UiField>
          </div>
          <UiError v-if="error" class="mt-3" :error="error" inline />
          <button type="submit" class="btn mt-3" :disabled="busy || !passOk">{{ t("settings.changePassword") }}</button>
        </form>
      </section>
      <section id="set-shortcuts" class="group-set">
        <div class="flex items-center"><h2 class="flex-1">{{ t("settings.shortcuts") }}</h2><button type="button" class="btn btn-quiet" :disabled="!Object.keys(keymap.overrides).length" @click="keymap.reset().catch(ui.fail)">{{ t("settings.resetAll") }}</button></div>
        <p class="text-muted">{{ t("settings.shortcutsHint") }}</p>
        <ul class="border-t border-line">
          <li v-if="!isAndroid" class="flex min-h-9 items-center gap-2 border-b border-line py-1">
            <span class="flex-1">{{ t("settings.globalShortcut") }}<span class="block text-xs text-muted">{{ t("settings.globalShortcutHint") }}</span></span>
            <button type="button" data-capture-keys class="btn min-w-36 font-mono text-xs" :class="recordingGlobal && 'border-accent! bg-accent-soft!'" :aria-label="t('settings.changeShortcut', { name: t('settings.globalShortcut') })" @click="recordingGlobal = !recordingGlobal" @keydown="recordGlobal" @blur="recordingGlobal = false">{{ recordingGlobal ? t("settings.press") : displayCombo(p.globalShortcut) || t("settings.unassigned") }}</button>
          </li>
          <li v-for="a in ACTIONS" :key="a" class="flex h-9 items-center gap-2 border-b border-line">
            <span class="flex-1">{{ t(`actions.${a}`) }}</span>
            <span v-if="keymap.conflictOf(a)" class="text-xs text-danger">{{ t("settings.shortcutConflict", { name: t(`actions.${keymap.conflictOf(a)}`) }) }}</span>
            <IconButton v-if="a in keymap.overrides" :icon="RotateCcw" :size="13" :label="t('settings.resetOne')" @click="keymap.assign(a, defaultCombo(a)).catch(ui.fail)" />
            <button type="button" data-capture-keys class="btn min-w-36 font-mono text-xs" :class="recording === a && 'border-accent! bg-accent-soft!'" :aria-label="t('settings.changeShortcut', { name: t(`actions.${a}`) })" @click="recording = recording === a ? null : a" @keydown="record($event, a)" @blur="recording = null">{{ recording === a ? t("settings.press") : displayCombo(keymap.combos[a]) || t("settings.unassigned") }}</button>
          </li>
        </ul>
      </section>
      <section id="set-about" class="group-set"><h2>{{ t("settings.about") }}</h2><AboutSection /></section>
    </ViewPage>
  </div>
</template>
<style scoped>
.group-set {
  display: flex;
  flex-direction: column;
  gap: 14px;
  padding: 18px 0 22px;
  border-top: 1px solid var(--line);
  scroll-margin-top: 8px;
}
.group-set:first-child {
  padding-top: 0;
  border-top: 0;
}
.group-set h2 {
  font-size: 14px;
  font-weight: 600;
}
</style>

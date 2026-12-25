import { defineStore } from "pinia";
import { computed, ref, watch } from "vue";
import { asLocale, setLocale } from "@/i18n";
import type { Preferences } from "@/ipc/bindings/Preferences";
import { preferencesGet, preferencesSet } from "@/ipc/commands";
import { appTheme, isDark, resolveTheme } from "@/lib/app-themes";
import { defaultPreferences } from "@/lib/defaults";
import { setNativeTheme } from "@/lib/window";

/** Theme and language are also kept outside the vault: the unlock screen needs them. */
const CACHE = "ui.look";

function cachedLook(): Partial<Preferences> {
  try {
    const v = JSON.parse(localStorage.getItem(CACHE) ?? "{}") as Partial<Preferences>;
    return {
      ...(typeof v.theme === "string" && { theme: v.theme }),
      ...(typeof v.locale === "string" && { locale: v.locale }),
    };
  } catch {
    return {};
  }
}

export const usePrefs = defineStore("prefs", () => {
  const value = ref<Preferences>({ ...defaultPreferences(), locale: asLocale(navigator.language), ...cachedLook() });
  const media = matchMedia("(prefers-color-scheme: dark)");
  const systemDark = ref(media.matches);
  media.addEventListener("change", (e) => (systemDark.value = e.matches));

  /** Theme on screen, with "system" already resolved. */
  const theme = computed(() => resolveTheme(value.value.theme, systemDark.value));
  const dark = computed(() => isDark(theme.value));
  watch(theme, (id) => (document.documentElement.dataset.theme = id), { immediate: true, flush: "sync" });
  /** The title bar only knows light and dark. */
  const native = computed(() => (appTheme(value.value.theme) ? (dark.value ? "dark" : "light") : value.value.theme));
  watch(native, (v) => void setNativeTheme(v).catch(() => undefined), { immediate: true });
  watch(() => value.value.locale, (l) => setLocale(asLocale(l)), { immediate: true, flush: "sync" });

  const cache = () =>
    localStorage.setItem(CACHE, JSON.stringify({ theme: value.value.theme, locale: value.value.locale }));

  async function load() {
    value.value = await preferencesGet();
    cache();
  }
  /** Applies at once and undoes it if the core refuses. */
  async function update(patch: Partial<Preferences>) {
    const before = value.value;
    value.value = { ...before, ...patch };
    try {
      await preferencesSet(value.value);
      cache();
    } catch (e) {
      value.value = before;
      throw e;
    }
  }
  return { value, theme, dark, load, update };
});

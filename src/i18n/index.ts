import { createI18n } from "vue-i18n";
import en from "./en";
import ptBR from "./pt-BR";
import { isAndroid } from "@/lib/platform";

export type Locale = "pt-BR" | "en";
export const LOCALES: readonly Locale[] = ["pt-BR", "en"];
export type Messages = typeof ptBR;

export const asLocale = (value: string): Locale => (value.toLowerCase().startsWith("pt") ? "pt-BR" : "en");

/** The texts are written for a computer, and they are the same on a phone or a tablet but for its name. */
export function forDevice<T>(messages: T): T {
  if (typeof messages === "string") return messages.replace(/(this) computer/gi, "$1 device").replace(/([nd]?este) computador/gi, "$1 aparelho") as T;
  if (Array.isArray(messages)) return messages.map(forDevice) as T;
  if (messages && typeof messages === "object") return Object.fromEntries(Object.entries(messages).map(([key, value]) => [key, forDevice(value as unknown)])) as T;
  return messages;
}

/** vue-i18n 11 interprets the messages (AST), without `new Function`: compatible with the CSP. */
export const i18n = createI18n({
  legacy: false,
  locale: "en",
  fallbackLocale: "en",
  messages: isAndroid ? { "pt-BR": forDevice(ptBR), en: forDevice(en) } : { "pt-BR": ptBR, en },
});

export const t = i18n.global.t as unknown as (key: string, named?: Record<string, unknown>, plural?: number) => string;

export function setLocale(locale: Locale) {
  i18n.global.locale.value = locale;
  document.documentElement.lang = locale;
}

import { createI18n } from "vue-i18n";
import en from "./en";
import ptBR from "./pt-BR";

export type Locale = "pt-BR" | "en";
export const LOCALES: readonly Locale[] = ["pt-BR", "en"];
export type Messages = typeof ptBR;

export const asLocale = (value: string): Locale => (value === "en" || value.startsWith("en-") ? "en" : "pt-BR");

/** O vue-i18n 11 interpreta as mensagens (AST), sem `new Function`: compatível com a CSP. */
export const i18n = createI18n({
  legacy: false,
  locale: "pt-BR",
  fallbackLocale: "en",
  messages: { "pt-BR": ptBR, en },
});

export const t = i18n.global.t as unknown as (key: string, named?: Record<string, unknown>, plural?: number) => string;

export function setLocale(locale: Locale) {
  i18n.global.locale.value = locale;
  document.documentElement.lang = locale;
}

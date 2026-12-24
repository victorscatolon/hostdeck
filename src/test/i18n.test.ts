import { baseCompile } from "@intlify/message-compiler";
import { describe, expect, it } from "vitest";
import en from "@/i18n/en";
import ptBR from "@/i18n/pt-BR";
import { ERROR_CODES } from "@/lib/errors";
import { ACTIONS } from "@/stores/keymap";

function flat(node: object, prefix = ""): Map<string, string> {
  return new Map(Object.entries(node).flatMap(([k, v]) => (typeof v === "string" ? [[prefix + k, v] as const] : [...flat(v as object, `${prefix}${k}.`)])));
}
const pt = flat(ptBR);
const us = flat(en);
const sources = import.meta.glob<string>(["../**/*.vue", "../**/*.ts", "!../test/**", "!../i18n/*", "!../ipc/**"], { query: "?raw", import: "default", eager: true });
const vars = (s: string) => [...new Set([...s.matchAll(/\{(\w+)\}/g)].map((m) => m[1]))].sort();

describe("translations", () => {
  it("pt-BR and en have the same keys, without empty text", () => {
    expect([...us.keys()].sort()).toEqual([...pt.keys()].sort());
    const empty = [...pt, ...us].filter(([k, v]) => !v.trim() && k !== "env.short.none");
    expect(empty).toEqual([]);
  });
  it("use the same variables and compile", () => {
    for (const [key, text] of pt) {
      expect(vars(us.get(key)!), key).toEqual(vars(text));
      for (const message of [text, us.get(key)!]) {
        const errors: string[] = [];
        baseCompile(message, { onError: (e) => errors.push(e.message) });
        expect(errors, `${key}: ${message}`).toEqual([]);
      }
    }
  });
  it("every key used in the code exists", () => {
    const missing: string[] = [];
    for (const [file, text] of Object.entries(sources)) {
      for (const [, key] of text.matchAll(/(?<![\w.])\$?t\(\s*["']([\w.]+)["']/g)) if (!pt.has(key)) missing.push(`${file}: ${key}`);
      // Assembled keys: at least the prefix must exist.
      for (const [, prefix] of text.matchAll(/(?<![\w.])\$?t\(\s*`([\w.]+\.)\$\{/g)) if (![...pt.keys()].some((k) => k.startsWith(prefix))) missing.push(`${file}: ${prefix}*`);
    }
    expect(missing).toEqual([]);
  });
  it("every core error says what happened and what to do; every action has a name", () => {
    for (const code of ERROR_CODES) {
      expect(pt.has(`errors.${code}.title`) && pt.has(`errors.${code}.action`), code).toBe(true);
    }
    for (const a of ACTIONS) expect(pt.has(`actions.${a}`), a).toBe(true);
  });
});

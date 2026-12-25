/** Table of variables: the shared value, the one of this computer, and both as text. */
import type { ApiParam } from "@/ipc/bindings/ApiParam";
import type { ApiValue } from "@/ipc/bindings/ApiValue";
import type { ApiVariable } from "@/ipc/bindings/ApiVariable";
import { fromBulk, toBulk } from "../bulk";
import { newApiValue, newApiVariable } from "./defaults";

export type LocalValues = Record<string, ApiValue>;
export const isStored = (v: ApiValue | undefined) => !!v && (v.secretId !== null || v.credential !== null);
export const sameValue = (a: ApiValue | undefined, b: ApiValue | undefined) => JSON.stringify(a ?? null) === JSON.stringify(b ?? null);

/** Rows without a name do not exist for the core. */
export const tidyVariables = (list: readonly ApiVariable[]): ApiVariable[] => list.map((v) => ({ ...v, key: v.key.trim() })).filter((v) => v.key);
/** Names that appear more than once: only the last one counts. */
export function repeatedNames(list: readonly ApiVariable[]): Set<string> {
  const seen = new Set<string>();
  const out = new Set<string>();
  for (const { key, enabled } of list) {
    const name = key.trim();
    if (!name || !enabled) continue;
    if (seen.has(name)) out.add(name);
    seen.add(name);
  }
  return out;
}

const asParam = (v: ApiVariable): ApiParam => ({ key: v.key, value: v.secret || isStored(v.value) ? "" : v.value.value, enabled: v.enabled, description: v.description });
export const variablesToText = (list: readonly ApiVariable[]) => toBulk(list.map(asParam));
/** The value of a secret is not in the text: it stays as it was, unless another one was typed. */
export function variablesFromText(text: string, before: readonly ApiVariable[]): ApiVariable[] {
  const left = [...before];
  return fromBulk(text, [], (): ApiParam => ({ key: "", value: "", enabled: true, description: "" })).map((p) => {
    const at = left.findIndex((v) => v.key === p.key);
    const old = at < 0 ? newApiVariable() : left.splice(at, 1)[0];
    const hidden = old.secret || isStored(old.value);
    return { ...old, key: p.key, enabled: p.enabled, description: p.description, value: hidden && !p.value ? old.value : newApiValue(p.value) };
  });
}

export interface LocalChange {
  key: string;
  value: ApiValue | null;
  secret: boolean;
}
/** What to write so that this computer has `after`. A variable that is gone, or was renamed, leaves no value behind. */
export function localChanges(before: LocalValues, after: LocalValues, variables: readonly ApiVariable[]): LocalChange[] {
  const secret = new Map(variables.map((v) => [v.key, v.secret]));
  const out: LocalChange[] = [];
  for (const key of Object.keys(before)) if (!(key in after) || !secret.has(key)) out.push({ key, value: null, secret: secret.get(key) ?? false });
  for (const [key, value] of Object.entries(after)) if (secret.has(key) && !sameValue(before[key], value)) out.push({ key, value, secret: secret.get(key)! });
  return out;
}

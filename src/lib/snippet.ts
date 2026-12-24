import type { Credential } from "@/ipc/bindings/Credential";
import type { CredentialRef } from "@/ipc/bindings/CredentialRef";
import type { Snippet } from "@/ipc/bindings/Snippet";

export interface SnippetVar {
  name: string;
  initial: string;
}

const VAR = /\{\{\s*([\p{L}\p{N}_-]+)\s*(?::([^}]*))?\}\}/gu;

/** Variables in the order they appear; the first default value found wins. */
export function snippetVars(body: string): SnippetVar[] {
  const found = new Map<string, string | undefined>();
  for (const m of body.matchAll(VAR)) {
    const initial = m[2] as string | undefined;
    if (!found.has(m[1]) || found.get(m[1]) === undefined) found.set(m[1], initial);
  }
  return [...found].map(([name, initial]) => ({ name, initial: initial ?? "" }));
}

export function fillSnippet(body: string, values: Record<string, string>): string {
  return body.replace(VAR, (whole: string, name: string) => (Object.hasOwn(values, name) ? values[name] : whole));
}

/** Whether the credential still exists and has that value. */
function resolves(ref: CredentialRef, byId: Map<string, Credential>) {
  const c = byId.get(ref.credentialId);
  return Boolean(ref.fieldId === null ? c?.secretId : c?.fields.find((f) => f.id === ref.fieldId)?.secretId);
}
/** Variables of the body filled with a credential. One that no longer exists is asked for like any other variable. */
export function snippetCredentials(s: Pick<Snippet, "body" | "credentials">, byId: Map<string, Credential>): Record<string, CredentialRef> {
  const out: Record<string, CredentialRef> = {};
  // `Object.hasOwn` would not be tracked by Vue in a form.
  const names = new Set(Object.keys(s.credentials));
  for (const { name } of snippetVars(s.body)) {
    const ref = names.has(name) ? s.credentials[name] : undefined;
    if (ref && resolves(ref, byId)) out[name] = ref;
  }
  return out;
}

export interface CredentialValue {
  ref: CredentialRef;
  secretId: string;
  /** Name of the credential, followed by that of the field. */
  label: string;
}
/** Values that can go into a command, in the order of the credentials. One-time code keys stay out. */
export const credentialValues = (list: Credential[]): CredentialValue[] =>
  list.flatMap((c) => [
    ...(c.secretId ? [{ ref: { credentialId: c.id, fieldId: null }, secretId: c.secretId, label: c.name }] : []),
    ...c.fields.flatMap((f) => (f.secretId ? [{ ref: { credentialId: c.id, fieldId: f.id }, secretId: f.secretId, label: `${c.name}: ${f.label}` }] : [])),
  ]);

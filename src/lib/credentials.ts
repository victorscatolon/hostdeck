/** Credentials ("keys" in the UI): search, expiry, saving and the actions shared by the page and the palette. */
import { t } from "@/i18n";
import type { Credential } from "@/ipc/bindings/Credential";
import type { Group } from "@/ipc/bindings/Group";
import { secretCopy } from "@/ipc/commands";
import { useEntities } from "@/stores/entities";
import { usePrefs } from "@/stores/prefs";
import { useTabs } from "@/stores/tabs";
import { useUi } from "@/stores/ui";
import { isCode } from "./errors";
import { score } from "./fuzzy";
import { saveWithSecrets, secretDraft, type SecretDraft } from "./secrets";
import { buildForest, flatten, scopedGroups } from "./tree";

// Search

/** Full name of each project, with the ones it is inside. */
export const projectPaths = (groups: Group[]): Map<string, string> =>
  new Map(flatten(buildForest(scopedGroups(groups, "credential"), []).roots).map((n) => [n.group.id, n.path.join(" / ")]));

/** Everything that can be searched. The values are not here because they never leave the core. */
export const credentialText = (c: Credential, project = "") =>
  [c.name, c.username, c.url, ...c.tags, project, ...c.fields.map((f) => f.label), c.notes].join(" ");

/** Matches in the name come first; without a search, the favourites. */
export function findCredentials(list: Credential[], query: string, paths: Map<string, string>): Credential[] {
  if (!query.trim()) return [...list].sort((a, b) => Number(b.favorite) - Number(a.favorite));
  return list
    .map((c) => {
      const any = score(query, credentialText(c, paths.get(c.groupId ?? "")));
      return { c, s: any && any + 1000 * Number(score(query, c.name) >= 100) };
    })
    .filter((x) => x.s > 0)
    .sort((a, b) => b.s - a.s)
    .map((x) => x.c);
}

// Expiry

export const SOON_DAYS = 14;
/** Local day as `YYYY-MM-DD`. */
export const localDay = (d = new Date()) =>
  [String(d.getFullYear()).padStart(4, "0"), String(d.getMonth() + 1).padStart(2, "0"), String(d.getDate()).padStart(2, "0")].join("-");

export interface Expiry {
  state: "expired" | "soon" | "later";
  /** Days left; 0 on the last valid day. */
  days: number;
}
export function expiryOf(expiresAt: string | null, today: string): Expiry | null {
  // In UTC every day has 24 hours, so the change to summer time does not take one away.
  const days = expiresAt ? Math.round((Date.parse(expiresAt) - Date.parse(today)) / 86_400_000) : NaN;
  if (Number.isNaN(days)) return null;
  return { days, state: days < 0 ? "expired" : days <= SOON_DAYS ? "soon" : "later" };
}

// Address

/** Address the browser can open, completing `example.com/x`; `null` when it is something else. */
export function webAddress(url: string): string | null {
  const text = url.trim();
  const full = /^https?:\/\//i.test(text) ? text : /^[\w-]+(\.[\w-]+)+(:\d+)?([/?#]|$)/.test(text) ? `https://${text}` : null;
  return full && URL.canParse(full) ? full : null;
}

// Form

export interface FieldDraft {
  id: string;
  label: string;
  secret: SecretDraft;
  removed: boolean;
}
export interface CredentialDraft {
  value: SecretDraft;
  totp: SecretDraft;
  /** Includes the removed ones, whose secrets still have to be deleted. */
  fields: FieldDraft[];
}
export const newField = (): FieldDraft => ({ id: crypto.randomUUID(), label: "", secret: secretDraft(null), removed: false });
export const credentialDraft = (c: Credential): CredentialDraft => ({
  value: secretDraft(c.secretId),
  totp: secretDraft(c.totpSecretId),
  fields: c.fields.map((f) => ({ id: f.id, label: f.label, secret: secretDraft(f.secretId), removed: false })),
});
export function removeField(f: FieldDraft) {
  f.removed = true;
  f.secret = { id: f.secret.id, value: "", removed: true };
}
/** A row added and left blank is not a field. */
export const isBlank = (f: FieldDraft) => !f.label.trim() && !f.secret.value && (!f.secret.id || f.secret.removed);

export const saveCredential = <T>(form: Credential, d: CredentialDraft, save: (c: Credential) => Promise<T>): Promise<T> =>
  saveWithSecrets([d.value, d.totp, ...d.fields.map((f) => f.secret)], ([secretId, totpSecretId, ...ids]) =>
    save({
      ...form,
      secretId,
      totpSecretId,
      fields: d.fields.flatMap((f, i) => (f.removed || isBlank(f) ? [] : [{ id: f.id, label: f.label.trim(), secretId: ids[i] }])),
    }),
  );

// Actions

export function copiedToast() {
  const s = usePrefs().value.clearClipboardSeconds;
  useUi().ok(t("secret.copied"), s ? t("secret.willClear", { s }) : undefined);
}
/** Runs what reads a secret. The sync does not bring secrets by default: when it is not here, says what to do. */
export async function readingSecret(read: () => Promise<unknown>): Promise<boolean> {
  try {
    await read();
    return true;
  } catch (e) {
    if (!isCode(e, "notFound")) throw e;
    useUi().toast("error", t("secret.missing"), t("secret.missingBody"), undefined, {
      label: t("actions.goTo", { name: t("nav.sync") }),
      run: () => Promise.resolve(useTabs().openSingleton("sync")),
    });
    return false;
  }
}
export async function copySecret(read: () => Promise<void>) {
  if (await readingSecret(read)) copiedToast();
}
export const copyValue = (secretId: string) => copySecret(() => secretCopy(secretId));

export async function deleteCredential(c: Credential) {
  const entities = useEntities();
  const snippets = entities.lists.snippet.filter((s) => Object.values(s.credentials).some((r) => r.credentialId === c.id));
  const ok = await useUi().confirm({
    title: t("credential.deleteTitle", { name: c.name }),
    body: t(snippets.length ? "credential.deleteUsed" : "credential.deleteBody"),
    items: snippets.map((s) => s.name),
    confirmLabel: t("common.delete"),
    danger: true,
  });
  if (ok) await entities.remove("credential", c.id);
}
/** The content moves up one level instead of vanishing with the project. */
export async function deleteProject(group: Group) {
  const ok = await useUi().confirm({
    title: t("project.deleteTitle", { name: group.name }),
    body: t("project.deleteBody"),
    confirmLabel: t("common.delete"),
    danger: true,
  });
  if (!ok) return;
  const entities = useEntities();
  for (const g of entities.lists.group.filter((x) => x.parentId === group.id)) await entities.save("group", { ...g, parentId: group.parentId });
  for (const c of entities.lists.credential.filter((x) => x.groupId === group.id)) await entities.save("credential", { ...c, groupId: group.parentId });
  await entities.remove("group", group.id);
}

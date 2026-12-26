/** The services, the page where each one creates tokens, and what a failure says about an account. */
import { GitMerge, GitPullRequest } from "@lucide/vue";
import { t } from "@/i18n";
import type { AppError } from "@/ipc/bindings/AppError";
import type { ForgeAccount } from "@/ipc/bindings/ForgeAccount";
import type { ForgeKind } from "@/ipc/bindings/ForgeKind";
import { useEntities } from "@/stores/entities";
import { useUi } from "@/stores/ui";
import { urlProblem } from "../observe/source-kinds";

export const KIND_NAMES: Record<ForgeKind, string> = { gitlab: "GitLab", github: "GitHub", gitea: "Gitea" };
export const KIND_ICONS = { gitlab: GitMerge, github: GitPullRequest, gitea: GitPullRequest };
export const KINDS: ForgeKind[] = ["gitlab", "github", "gitea"];
const DEFAULT_URL: Record<ForgeKind, string> = { gitlab: "https://gitlab.com", github: "https://github.com", gitea: "" };

export const newAccount = (kind: ForgeKind = "gitlab"): ForgeAccount => ({
  id: "", name: KIND_NAMES[kind], kind, url: DEFAULT_URL[kind], hostId: null, secretId: null, caCertPath: null, allowPlainHttp: false, color: null,
  tokenExpiresOn: null, notifyReviews: true, notifyPipelines: true, notifyComments: true,
});

export const tidyAccount = (a: ForgeAccount): ForgeAccount => ({
  ...a, name: a.name.trim(), url: a.url.trim().replace(/\/+$/, ""), hostId: a.hostId || null, caCertPath: a.caCertPath?.trim() || null,
});

/** The core has the last word; this only asks before sending. */
export function sendsInClear(a: ForgeAccount): boolean {
  if (a.hostId || urlProblem(a.url)) return false;
  const url = new URL(a.url.trim());
  return url.protocol === "http:" && !/^(localhost|127\.|\[::1\])/.test(url.hostname);
}

/** `null` while the address cannot be used. */
export function tokenPage(kind: ForgeKind, address: string): string | null {
  if (urlProblem(address)) return null;
  const base = address.trim().replace(/\/+$/, "");
  if (kind === "gitlab") return `${base}/-/user_settings/personal_access_tokens?name=Hostdeck&scopes=api`;
  if (kind === "github") return `${base}/settings/tokens/new?description=Hostdeck&scopes=repo,read:org`;
  return `${base}/user/settings/applications`;
}

/** With what the app uses already filled in. */
const granularPage = (address: string) => `${address.trim().replace(/\/+$/, "")}/settings/personal-access-tokens/new?name=Hostdeck&contents=write&pull_requests=write&issues=write&actions=write&statuses=read`;

export function tutorial(kind: ForgeKind, address: string): { ways: { id: string; label: string; steps: string[]; url: string | null }[]; problems: { when: string; then: string }[] } {
  const button = { button: t("observe.source.test") };
  const url = tokenPage(kind, address);
  const steps = (way: "gitlab" | "classic" | "granular" | "gitea", names: readonly string[]) => names.map((s) => t(`forge.tutorial.${way}.${s}`, button));
  const github = kind === "github";
  const own = kind === "gitea" ? steps("gitea", ["open", "name", "scope", "access", "copy", "test"]) : steps("gitlab", ["open", "name", "expiry", "scope", "copy", "test"]);
  return {
    ways: github
      ? [
          { id: "classic", label: t("forge.tutorial.classic.label"), steps: steps("classic", ["open", "expiry", "scope", "copy", "sso", "test"]), url },
          { id: "granular", label: t("forge.tutorial.granular.label"), steps: steps("granular", ["open", "owner", "repos", "permissions", "copy", "approval", "test"]), url: url && granularPage(address) },
        ]
      : [{ id: kind, label: KIND_NAMES[kind], steps: own, url }],
    problems: (["refused", "scope", ...(github ? (["sso"] as const) : []), "disabled", "silent"] as const).map((p) => ({ when: t(`forge.tutorial.problem.${p}.when`), then: t(`forge.tutorial.problem.${p}.then`, { scope: { gitlab: "api", github: "repo", gitea: "write:repository" }[kind] }) })),
  };
}

export type Health = "ok" | "offline" | "refused" | "failed";
/** Without the VPN there is no answer, which is normal; only a refused token asks for a new one. */
export function healthOf(error: AppError | null): Health {
  if (!error) return "ok";
  if (error.code === "network" || error.code === "timeout") return "offline";
  return error.code === "authFailed" ? "refused" : "failed";
}

export async function deleteAccount(account: ForgeAccount) {
  const ok = await useUi().confirm({ title: t("forge.account.deleteTitle", { name: account.name }), body: t("forge.account.deleteBody"), confirmLabel: t("common.delete"), danger: true });
  if (ok) await useEntities().remove("forgeAccount", account.id);
}

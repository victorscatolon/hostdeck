import { t } from "@/i18n";
import type { ApiVisibleVariable } from "@/ipc/bindings/ApiVisibleVariable";
import { VAULT } from "./variables";

export function valueText(v: ApiVisibleVariable): string {
  if (v.secret) return "••••••";
  if (v.dynamic) return t("api.pane.variable.dynamic");
  return v.value || t("api.pane.variable.empty");
}
/** "Environment: Staging, only on this computer". */
export function originText(v: ApiVisibleVariable): string {
  if (v.key.startsWith(VAULT)) return t("api.pane.variable.vault");
  if (v.dynamic) return t("api.pane.variable.scope.dynamic");
  const scope = t(`api.pane.variable.scope.${v.scope}`);
  const text = v.origin && v.scope !== "global" ? t("api.pane.variable.from", { scope, name: v.origin }) : scope;
  return v.local ? t("api.pane.variable.local", { origin: text }) : text;
}

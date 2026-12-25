/** What the form of each kind of source asks for. */
import { Activity, BellRing, Braces, ChartArea, ChartSpline, Cloud, CloudCog, Cloudy, Flame, LayoutDashboard, ScrollText } from "@lucide/vue";
import type { Component } from "vue";
import type { ObserveSource } from "@/ipc/bindings/ObserveSource";
import type { SourceKind } from "@/ipc/bindings/SourceKind";
import type { SourceOptions } from "@/ipc/bindings/SourceOptions";

export interface SourceForm {
  /** Proper name; `null` is translated. */
  name: string | null;
  icon: Component;
  /** Example of the address; `null` when the address is always the same. */
  url: string | null;
  /** `token`: always one. `optional`: none, a token, or a user and password. */
  auth: "none" | "token" | "optional";
  /** SSH host, private CA. */
  route: boolean;
  options: (keyof SourceOptions)[];
}
export const SOURCE_FORMS: Record<SourceKind, SourceForm> = {
  prometheus: { name: "Prometheus", icon: Flame, url: "http://localhost:9090", auth: "optional", route: true, options: ["orgId"] },
  grafana: { name: "Grafana", icon: LayoutDashboard, url: "https://grafana.example.com", auth: "token", route: true, options: ["orgId"] },
  signoz: { name: "SigNoz", icon: ChartArea, url: "https://signoz.example.com", auth: "token", route: true, options: [] },
  newRelic: { name: "New Relic", icon: ChartSpline, url: null, auth: "token", route: false, options: ["region", "accountId"] },
  loki: { name: "Loki", icon: ScrollText, url: "http://localhost:3100", auth: "optional", route: true, options: ["orgId"] },
  alertmanager: { name: "Alertmanager", icon: BellRing, url: "http://localhost:9093", auth: "optional", route: true, options: [] },
  gcp: { name: "Google Cloud", icon: Cloud, url: null, auth: "none", route: false, options: ["profile", "projectId"] },
  azure: { name: "Azure", icon: Cloudy, url: null, auth: "none", route: false, options: ["profile", "subscriptionId", "workspaceId"] },
  aws: { name: "AWS", icon: CloudCog, url: null, auth: "none", route: false, options: ["profile", "region"] },
  httpCheck: { name: null, icon: Activity, url: "https://example.com/health", auth: "none", route: true, options: [] },
  httpJson: { name: null, icon: Braces, url: "https://api.example.com/status", auth: "optional", route: true, options: ["jsonPath"] },
};
export const SOURCE_KINDS = Object.keys(SOURCE_FORMS) as SourceKind[];
/** Without these the source cannot answer. The rest falls back to what the tool or its CLI has as default. */
const REQUIRED: Partial<Record<SourceKind, (keyof SourceOptions)[]>> = { newRelic: ["accountId"], gcp: ["projectId"], azure: ["subscriptionId"], aws: ["region"] };
export const requires = (kind: SourceKind, field: keyof SourceOptions) => REQUIRED[kind]?.includes(field) ?? false;

export const newSource = (kind: SourceKind = "prometheus"): ObserveSource => ({
  id: "",
  name: "",
  kind,
  url: "",
  hostId: null,
  username: "",
  secretId: null,
  caCertPath: null,
  allowPlainHttp: false,
  environment: "none",
  options: { region: kind === "newRelic" ? "us" : "", accountId: "", projectId: "", subscriptionId: "", workspaceId: "", profile: "", orgId: "", jsonPath: "" },
});

/** Only what the kind uses is saved; the rest would be left over from another card. */
export function tidySource(source: ObserveSource): ObserveSource {
  const form = SOURCE_FORMS[source.kind];
  const empty = newSource(source.kind).options;
  const options = Object.fromEntries((Object.keys(empty) as (keyof SourceOptions)[]).map((k) => [k, form.options.includes(k) ? source.options[k].trim() : ""])) as unknown as SourceOptions;
  return {
    ...source,
    name: source.name.trim(),
    url: form.url ? source.url.trim() : "",
    hostId: form.route ? source.hostId : null,
    caCertPath: form.route ? source.caCertPath?.trim() || null : null,
    username: form.auth === "optional" ? source.username.trim() : "",
    allowPlainHttp: form.url ? source.allowPlainHttp : false,
    options,
  };
}

const isLoopback = (host: string) => host === "localhost" || host.endsWith(".localhost") || host === "[::1]" || /^127\.\d+\.\d+\.\d+$/.test(host);
/** The token would cross the network without encryption. The core refuses too; asking before saving avoids a source that never works. */
export function sendsInClear(source: ObserveSource, hasSecret: boolean): boolean {
  if (!hasSecret || source.hostId || !URL.canParse(source.url)) return false;
  const url = new URL(source.url);
  return url.protocol === "http:" && !isLoopback(url.hostname);
}
export function urlProblem(text: string): "required" | "invalid" | "credentials" | null {
  if (!text.trim()) return "required";
  if (!URL.canParse(text.trim())) return "invalid";
  const url = new URL(text.trim());
  if (!/^https?:$/.test(url.protocol) || !url.hostname) return "invalid";
  return url.username || url.password ? "credentials" : null;
}

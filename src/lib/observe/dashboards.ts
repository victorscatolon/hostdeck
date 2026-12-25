/** Actions on dashboards, widgets and sources, shared by the list, the pane and the dialogs. */
import { open, save } from "@tauri-apps/plugin-dialog";
import { t, i18n } from "@/i18n";
import type { CatalogItem } from "@/ipc/bindings/CatalogItem";
import type { CatalogKind } from "@/ipc/bindings/CatalogKind";
import type { Dashboard } from "@/ipc/bindings/Dashboard";
import type { ObserveSource } from "@/ipc/bindings/ObserveSource";
import type { Signal } from "@/ipc/bindings/Signal";
import type { SourceKind } from "@/ipc/bindings/SourceKind";
import type { SourceRef } from "@/ipc/bindings/SourceRef";
import type { Unit } from "@/ipc/bindings/Unit";
import type { Widget } from "@/ipc/bindings/Widget";
import { dashboardExport, dashboardImport, observeCatalog } from "@/ipc/commands";
import { ENGINES } from "@/lib/engines";
import { isSsh } from "@/lib/host";
import { useEntities } from "@/stores/entities";
import { useTabs } from "@/stores/tabs";
import { useUi } from "@/stores/ui";
import { capabilitiesFor } from "./explore-query";
import { SOURCE_FORMS } from "./source-kinds";

export const newDashboard = (): Dashboard => ({ id: "", name: "", favorite: false, rangeMinutes: 60, refreshSecs: 30, variables: [] });
export const kindName = (kind: SourceKind) => SOURCE_FORMS[kind].name ?? t(`observe.source.kind.${kind}`);
export const openDashboard = (id: string) => useTabs().open({ kind: "dashboard", dashboardId: id });
export const widgetsOf = (id: string) => useEntities().lists.widget.filter((w) => w.dashboardId === id);

/** Our text wins over the name of the core, which is in English. */
export function presetName(id: string, name = ""): string {
  const key = `observe.dashboard.preset.${id}`;
  return /^\w+$/.test(id) && i18n.global.te(key) ? t(key) : name || id;
}
/** The tables of the databases have no unit. */
const PRESET_UNITS: Record<string, Unit> = { databaseSize: "bytes", cacheHitRatio: "percent", replicationLag: "seconds" };
export const presetUnit = (preset: string): Unit => PRESET_UNITS[preset] ?? "none";

export interface RefOption {
  value: string;
  label: string;
  ref: SourceRef;
}
const refKey = (ref: SourceRef) => (ref.type === "source" ? `s:${ref.sourceId}` : ref.type === "host" ? `h:${ref.hostId}` : `d:${ref.connectionId}`);
export const optionKey = (ref: SourceRef | null) => (ref ? refKey(ref) : "");
/** Everything that answers at least one of the signals. */
export function refOptions(signals?: readonly Signal[]): RefOption[] {
  const { lists } = useEntities();
  const all: RefOption[] = [
    ...lists.observeSource.map((s) => ({ ref: { type: "source", sourceId: s.id } as const, label: s.name === kindName(s.kind) ? s.name : `${s.name} · ${kindName(s.kind)}` })),
    ...lists.host.filter(isSsh).map((h) => ({ ref: { type: "host", hostId: h.id } as const, label: `${h.name} · ${t("observe.source.host")}` })),
    ...lists.dbConnection.filter((d) => ENGINES[d.driver].sql).map((d) => ({ ref: { type: "database", connectionId: d.id } as const, label: `${d.name} · ${t(`db.driver.${d.driver}`)}` })),
  ].map((o) => ({ ...o, value: refKey(o.ref) }));
  return signals ? all.filter((o) => capabilitiesFor(o.ref)?.signals.some((s) => signals.includes(s)) ?? true) : all;
}

export const catalogOf = (source: SourceRef, kind: CatalogKind, opId: string, text = "", dataSource = ""): Promise<CatalogItem[]> => observeCatalog(source, { kind, text, dataSource }, opId);

export const usesSource = (w: Widget, id: string) => w.source?.type === "source" && w.source.sourceId === id;

export async function deleteSource(source: ObserveSource) {
  const entities = useEntities();
  const items = entities.lists.widget
    .filter((w) => usesSource(w, source.id) && entities.dashboardById.has(w.dashboardId))
    .map((w) => `${entities.dashboardById.get(w.dashboardId)!.name}: ${w.title}`);
  const ok = await useUi().confirm({
    title: t("observe.source.deleteTitle", { name: source.name }),
    body: t(items.length ? "observe.source.deleteUsed" : "observe.source.deleteBody"),
    items,
    confirmLabel: t("common.delete"),
    danger: true,
  });
  if (ok) await entities.remove("observeSource", source.id);
}
export async function deleteDashboard(dashboard: Dashboard) {
  const entities = useEntities();
  const n = widgetsOf(dashboard.id).length;
  const ok = await useUi().confirm({ title: t("observe.dashboard.deleteTitle", { name: dashboard.name }), body: t("observe.dashboard.deleteBody", { n }, n), confirmLabel: t("common.delete"), danger: true });
  if (!ok) return;
  await entities.remove("dashboard", dashboard.id);
  useTabs().closeWhere((p) => p.kind === "dashboard" && p.dashboardId === dashboard.id);
  // The core deletes them together.
  await entities.reloadKinds(["widget"]);
}
export async function deleteWidget(widget: Widget) {
  const ok = await useUi().confirm({ title: t("observe.dashboard.deleteWidget", { name: widget.title }), body: t("common.cannotUndo"), confirmLabel: t("common.delete"), danger: true });
  if (ok) await useEntities().remove("widget", widget.id);
}
/** A dashboard with its widgets. If one fails, nothing is left behind. */
export async function createDashboard(dashboard: Dashboard, widgets: readonly Omit<Widget, "id" | "dashboardId">[]): Promise<Dashboard> {
  const entities = useEntities();
  const saved = await entities.save("dashboard", { ...dashboard, id: "" });
  try {
    for (const w of widgets) await entities.save("widget", { ...w, id: "", dashboardId: saved.id });
  } catch (e) {
    await entities.remove("dashboard", saved.id).catch(() => undefined);
    await entities.reloadKinds(["widget"]).catch(() => undefined);
    throw e;
  }
  return saved;
}
export const duplicateDashboard = (dashboard: Dashboard) => createDashboard({ ...dashboard, favorite: false, name: t("common.copyOf", { name: dashboard.name }) }, widgetsOf(dashboard.id));
export async function renameDashboard(dashboard: Dashboard) {
  const name = await useUi().prompt({ title: t("observe.dashboard.renameTitle", { name: dashboard.name }), label: t("common.name"), value: dashboard.name, confirmLabel: t("common.save") });
  if (name?.trim()) await useEntities().save("dashboard", { ...dashboard, name: name.trim() });
}

const FILTERS = () => [{ name: t("observe.dashboard.file"), extensions: ["json"] }];
export async function exportDashboard(dashboard: Dashboard) {
  if (!(await useUi().confirm({ title: t("observe.dashboard.exportTitle", { name: dashboard.name }), body: t("observe.dashboard.exportBody"), confirmLabel: t("observe.dashboard.export") }))) return;
  const path = await save({ defaultPath: `${dashboard.name.replace(/[^\p{L}\p{N} _.-]+/gu, "-") || "dashboard"}.json`, filters: FILTERS() });
  if (!path) return;
  await dashboardExport(dashboard.id, path);
  useUi().ok(t("observe.dashboard.exported"));
}
export async function importDashboard() {
  const path = await open({ multiple: false, filters: FILTERS() });
  if (!path) return false;
  const { id } = await dashboardImport(path);
  await useEntities().reloadKinds(["dashboard", "widget"]);
  openDashboard(id);
  return true;
}

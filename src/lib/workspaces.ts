import { t } from "@/i18n";
import type { Workspace } from "@/ipc/bindings/Workspace";
import { useEntities } from "@/stores/entities";
import { useTabs } from "@/stores/tabs";
import { useUi } from "@/stores/ui";
import { parseLayout, toJson } from "./workspace";

export async function saveWorkspace(name: string, existing?: Workspace) {
  const layout = toJson(useTabs().snapshot());
  await useEntities().save("workspace", { id: existing?.id ?? "", name, layout, updatedAt: Date.now() });
  useUi().ok(t("workspaces.saved", { name }));
}
export async function openWorkspace(ws: Workspace) {
  const layout = parseLayout(ws.layout);
  if (!layout) return useUi().toast("error", t("workspaces.invalid", { name: ws.name }), t("workspaces.invalidAction"));
  await useTabs().restore(layout);
}

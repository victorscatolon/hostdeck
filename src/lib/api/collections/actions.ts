/** Actions on collections, shared by the side bar, the page, the palette and the panes. They show their own errors. */
import { open } from "@/lib/dialog";
import { Braces, Columns2, Copy, Download, FileInput, FolderGit2, FolderOpen, Globe, ListChecks, Pencil, RefreshCw, Server, Star, Trash2, Unlink } from "@lucide/vue";
import { isAndroid } from "@/lib/platform";
import type { MenuItem } from "@/components/ui/types";
import { t } from "@/i18n";
import type { ApiCollection } from "@/ipc/bindings/ApiCollection";
import type { ApiEnvironment } from "@/ipc/bindings/ApiEnvironment";
import type { ApiRequest } from "@/ipc/bindings/ApiRequest";
import type { ApiRunItem } from "@/ipc/bindings/ApiRunItem";
import type { Host } from "@/ipc/bindings/Host";
import * as ipc from "@/ipc/commands";
import { failApi } from "@/lib/api/errors";
import { leaves, type PaneSpec, type SplitDir } from "@/lib/layout";
import { useApi } from "@/stores/api";
import { DECK_TAB, useTabs } from "@/stores/tabs";
import { useUi, type DialogMap } from "@/stores/ui";
import { newApiCollection, newApiRequest } from "./defaults";

/** Shows the error instead of rejecting: most callers are clicks. */
const safely =
  <A extends unknown[], R>(run: (...args: A) => Promise<R>) =>
  async (...args: A): Promise<R | undefined> => {
    try {
      return await run(...args);
    } catch (e) {
      failApi(e);
      return undefined;
    }
  };

const ofApi = (pane: PaneSpec, collectionId?: string): pane is Extract<PaneSpec, { kind: "api" }> => pane.kind === "api" && (collectionId === undefined || pane.collectionId === collectionId);

export interface OpenApiOptions {
  requestId?: string | null;
  /** Opens as an unsaved request. */
  draft?: ApiRequest;
  split?: SplitDir;
}
/** Shows the pane of a collection, the active one first, or opens it. */
export function openApi(collectionId: string, { requestId = null, draft, split }: OpenApiOptions = {}): string {
  const tabs = useTabs();
  const asks = requestId !== null || draft !== undefined;
  const added = asks ? [{ requestId, ...(draft && { draft }) }] : [];
  const fresh: PaneSpec = { kind: "api", collectionId, open: added, active: 0 };
  if (split) return tabs.open(fresh, split);
  const active = tabs.activeLeaf;
  const found = active && ofApi(active.pane, collectionId) ? active : tabs.tabs.flatMap((x) => leaves(x.root)).find((l) => ofApi(l.pane, collectionId));
  if (!found || !ofApi(found.pane)) return tabs.open(fresh);
  if (asks) {
    const show = tabs.hooks.get(found.id)?.openRequest;
    if (show) show(requestId, draft);
    else {
      // Not on screen yet since the session came back: it opens with one more request.
      const known = requestId === null ? -1 : found.pane.open.findIndex((o) => o.requestId === requestId);
      const list = known >= 0 ? found.pane.open : [...found.pane.open, ...added];
      tabs.setPane(found.id, { ...found.pane, open: list, active: known >= 0 ? known : list.length - 1 });
    }
  }
  tabs.focusLeaf(found.id, true);
  return found.id;
}
export const openRequest = (collectionId: string, requestId: string, split?: SplitDir) => openApi(collectionId, { requestId, split });
export const openRunner = (collectionId: string, items: ApiRunItem[] = [], split?: SplitDir) => useTabs().open({ kind: "apiRun", collectionId, items }, split);

/** Collection to use when the user did not say which: the one on screen, the only one, or the chosen one. `null` cancels. */
async function chooseCollection(title: string): Promise<ApiCollection | null> {
  const api = useApi();
  const pane = useTabs().activeLeaf?.pane;
  const current = pane && (pane.kind === "api" || pane.kind === "apiRun") ? api.collectionById.get(pane.collectionId) : undefined;
  if (current) return current;
  const list = api.collections.filter((c) => !c.link?.error);
  if (list.length === 1) return list[0];
  if (!list.length) return api.saveCollection({ ...newApiCollection(), name: t("api.shell.collection.firstName") });
  const id = await new Promise<string | null>((resolve) =>
    useUi().open("notesPick", { title, items: list.map((c) => ({ id: c.id, label: c.name, detail: c.link ? c.link.path : undefined })), resolve }),
  );
  return (id && api.collectionById.get(id)) || null;
}
/** Opens an unsaved request, optionally filled. */
export const newRequest = safely(async (fill: Partial<ApiRequest> = {}, hostId?: string) => {
  const collection = await chooseCollection(t("api.shell.collection.choose"));
  if (!collection) return;
  if (hostId !== undefined) useApi().selectHost(collection.id, hostId);
  openApi(collection.id, { draft: { ...newApiRequest(collection.id), ...fill, id: "", collectionId: collection.id, folderId: null } });
});
export const newRequestThrough = (host: Host) => newRequest({ url: "http://localhost" }, host.id);

export const newCollection = (groupId: string | null = null) => useUi().open("apiCollection", { value: newApiCollection(groupId) });
export const importApis = (props: DialogMap["apiImport"] = {}) => useUi().open("apiImport", props);

/** Opens a folder that already has a collection. */
export const openLinkedFolder = safely(async () => {
  const path = await open({ directory: true, title: t("api.shell.link.openTitle") });
  if (!path) return;
  const api = useApi();
  const collection = api.keep(await ipc.apiLinkOpen(path));
  await api.loadLocal(collection.id);
  useUi().ok(t("api.shell.link.opened", { name: collection.name }));
  openApi(collection.id);
});
export const locateFolder = safely(async (collection: ApiCollection) => {
  const path = await open({ directory: true, title: t("api.shell.link.locate") });
  if (!path) return;
  const api = useApi();
  api.keep(await ipc.apiLinkLocate(collection.id, path));
  await api.loadTree(collection.id);
});
export const detachFolder = safely(async (collection: ApiCollection) => {
  const ok = await useUi().confirm({ title: t("api.shell.link.detachTitle", { name: collection.name }), body: t("api.shell.link.detachBody"), confirmLabel: t("api.shell.link.detach") });
  if (!ok) return;
  useApi().keep(await ipc.apiLinkDetach(collection.id));
  useUi().ok(t("api.shell.link.detached", { name: collection.name }));
});

export const saveCollection = safely((value: ApiCollection) => useApi().saveCollection(value));
export const duplicateCollection = safely((id: string) => useApi().duplicateCollection(id));
export const deleteCollection = safely(async (collection: ApiCollection) => {
  const linked = collection.link !== null;
  const ok = await useUi().confirm({
    title: t(linked ? "api.shell.collection.unlinkTitle" : "api.shell.collection.deleteTitle", { name: collection.name }),
    body: t(linked ? "api.shell.collection.unlinkBody" : "api.shell.collection.deleteBody"),
    confirmLabel: t(linked ? "api.shell.collection.unlink" : "common.delete"),
    danger: true,
  });
  if (!ok) return;
  await useApi().removeCollection(collection.id);
  useTabs().closeWhere((p) => (p.kind === "api" || p.kind === "apiRun") && p.collectionId === collection.id);
});
export const selectEnvironment = safely((collectionId: string, environmentId: string | null) => useApi().selectEnvironment(collectionId, environmentId));

/** Says which one is production, unless its name already does. */
const environmentLabel = (e: ApiEnvironment) => {
  const mark = t("env.production");
  return e.environment === "production" && !e.name.toLowerCase().includes(mark.toLowerCase()) ? `${e.name} · ${mark}` : e.name;
};
/** Environments of a collection, with a mark on the active one. */
export function environmentMenu(collectionId: string): MenuItem[] {
  const api = useApi();
  const active = api.activeEnvironment(collectionId)?.id ?? null;
  const item = (id: string | null, label: string): MenuItem => ({ label, checked: active === id, run: () => void selectEnvironment(collectionId, id) });
  return [
    item(null, t("api.shell.environment.none")),
    ...api.environmentsOf(collectionId).map((e) => item(e.id, environmentLabel(e))),
    { separator: true },
    { label: t("api.shell.environment.manage"), icon: Globe, run: () => useUi().open("apiEnvironments", { collectionId, environmentId: active ?? undefined }) },
  ];
}

export function collectionMenu(collection: ApiCollection): MenuItem[] {
  const ui = useUi();
  const api = useApi();
  const { id, link } = collection;
  const gone = link?.error != null;
  const active = api.activeEnvironment(id)?.id ?? null;
  return [
    { label: t("api.shell.menu.open"), icon: Braces, run: () => openApi(id) },
    { label: t("api.shell.menu.openBeside"), icon: Columns2, disabled: useTabs().activeId === DECK_TAB, run: () => openApi(id, { split: "row" }) },
    { label: t("api.shell.menu.run"), icon: ListChecks, disabled: gone, run: () => openRunner(id) },
    { label: t("common.edit"), icon: Pencil, disabled: gone, run: () => ui.open("apiCollection", { value: collection }) },
    { separator: true },
    { label: t("api.shell.environment.none"), checked: active === null, run: () => void selectEnvironment(id, null) },
    ...api.environmentsOf(id).map((e): MenuItem => ({ label: environmentLabel(e), checked: active === e.id, run: () => void selectEnvironment(id, e.id) })),
    { label: t("api.shell.environment.manage"), icon: Globe, run: () => ui.open("apiEnvironments", { collectionId: id }) },
    { separator: true },
    { label: t("api.shell.menu.import"), icon: FileInput, disabled: gone, run: () => importApis({ collectionId: id }) },
    { label: t("api.shell.menu.export"), icon: Download, disabled: gone, run: () => ui.open("apiExport", { collectionId: id }) },
    { label: t("api.shell.menu.spec"), icon: RefreshCw, disabled: gone, run: () => ui.open("apiSpec", { collectionId: id }) },
    ...(link
      ? [
          { label: t("api.shell.link.locate"), icon: FolderOpen, run: () => void locateFolder(collection) },
          { label: t("api.shell.link.detach"), icon: Unlink, disabled: gone, run: () => void detachFolder(collection) },
        ]
      : isAndroid ? [] : [{ label: t("api.shell.link.create"), icon: FolderGit2, run: () => ui.open("apiLink", { collectionId: id }) }]),
    { separator: true },
    { label: t("common.duplicate"), icon: Copy, disabled: gone, run: () => void duplicateCollection(id) },
    { label: t(collection.favorite ? "common.unfavorite" : "common.favorite"), icon: Star, disabled: gone, run: () => void saveCollection({ ...collection, favorite: !collection.favorite }) },
    { separator: true },
    { label: t(link ? "api.shell.collection.unlink" : "common.delete"), icon: link ? Unlink : Trash2, danger: true, run: () => void deleteCollection(collection) },
  ];
}
/** Entry of the menu of a host. */
export const hostRequestItem = (host: Host): MenuItem => ({ label: t("api.shell.menu.fromHost"), icon: Server, run: () => void newRequestThrough(host) });

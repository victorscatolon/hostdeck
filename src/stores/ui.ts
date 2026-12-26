import { defineStore } from "pinia";
import { computed, ref, shallowRef } from "vue";
import { t } from "@/i18n";
import type { ApiCollection } from "@/ipc/bindings/ApiCollection";
import type { ApiFolder } from "@/ipc/bindings/ApiFolder";
import type { AppError } from "@/ipc/bindings/AppError";
import type { Board } from "@/ipc/bindings/Board";
import type { BoardAccount } from "@/ipc/bindings/BoardAccount";
import type { BoardColumn } from "@/ipc/bindings/BoardColumn";
import type { BoardLink } from "@/ipc/bindings/BoardLink";
import type { CardSummary } from "@/ipc/bindings/CardSummary";
import type { CreateResult } from "@/ipc/bindings/CreateResult";
import type { MoveRequest } from "@/ipc/bindings/MoveRequest";
import type { MoveStop } from "@/ipc/bindings/MoveStop";
import type { Credential } from "@/ipc/bindings/Credential";
import type { Danger } from "@/ipc/bindings/Danger";
import type { Dashboard } from "@/ipc/bindings/Dashboard";
import type { DbConnection } from "@/ipc/bindings/DbConnection";
import type { FileRef } from "@/ipc/bindings/FileRef";
import type { Forward } from "@/ipc/bindings/Forward";
import type { Group } from "@/ipc/bindings/Group";
import type { Host } from "@/ipc/bindings/Host";
import type { Identity } from "@/ipc/bindings/Identity";
import type { Notebook } from "@/ipc/bindings/Notebook";
import type { ForgeAccount } from "@/ipc/bindings/ForgeAccount";
import type { ForgeKind } from "@/ipc/bindings/ForgeKind";
import type { PullAction } from "@/ipc/bindings/PullAction";
import type { PullDetail } from "@/ipc/bindings/PullDetail";
import type { ObserveSource } from "@/ipc/bindings/ObserveSource";
import type { RemoteDesktop } from "@/ipc/bindings/RemoteDesktop";
import type { Snippet } from "@/ipc/bindings/Snippet";
import type { TerminalConnection } from "@/ipc/bindings/TerminalConnection";
import type { TerminalProfile } from "@/ipc/bindings/TerminalProfile";
import type { Widget } from "@/ipc/bindings/Widget";
import { toAppError } from "@/lib/errors";
import type { ImportArea } from "@/lib/import-sources";
import { compact } from "@/lib/platform";

/** Button in the notice, which is dismissed when used. */
export interface ToastAction {
  label: string;
  run: () => Promise<unknown>;
}
export interface Toast {
  id: number;
  tone: "info" | "ok" | "error";
  title: string;
  body?: string;
  error?: AppError;
  action?: ToastAction;
}

export interface ConfirmOptions {
  title: string;
  body?: string;
  items?: string[];
  confirmLabel?: string;
  danger?: boolean;
  /** Requires typing this text. */
  typed?: string;
}
export interface PromptOptions {
  title: string;
  label: string;
  value?: string;
  hint?: string;
  password?: boolean;
  confirmLabel?: string;
  /** Selects only the name, without the extension. */
  selectStem?: boolean;
}

/** Properties of each dialog; `resolve` exists in those that return an answer. */
export interface DialogMap {
  host: { value: Host };
  group: { value: Group };
  identity: { value: Identity };
  credential: { value: Credential };
  database: { value: DbConnection };
  desktop: { value: RemoteDesktop };
  terminalConnection: { value: TerminalConnection; onSaved?: () => void };
  forward: { value: Forward };
  profile: { value: TerminalProfile };
  snippet: { value: Snippet };
  runSnippet: { snippet: Snippet; hostIds: string[] };
  /** Without `areas`, every source. */
  import: { areas?: ImportArea[] };
  confirm: ConfirmOptions & { resolve: (ok: boolean) => void };
  prompt: PromptOptions & { resolve: (value: string | null) => void };
  danger: { dangers: Danger[]; connection: DbConnection; resolve: (typed: string[] | null) => void };
  /** `knownAs` is the address under which the key was kept, when it is not the one shown. */
  hostKeyChanged: { host: Pick<Host, "name" | "address" | "port">; knownAs?: string; error: AppError; retry?: () => void };
  /** A file of a server or this computer, or text that is already here. */
  pickDatabase: { file?: FileRef; sql?: { name: string; text: string } };
  dumpRestore: { mode: "dump" | "restore"; connection: DbConnection; path?: string };
  workspaces: Record<string, never>;
  update: Record<string, never>;
  notesExport: { notebookId: string };
  /** Chooses one item from a list, with a filter. */
  notesPick: { title: string; items: { id: string; label: string; detail?: string }[]; resolve: (id: string | null) => void };
  /** `null` cancels the rename. */
  noteLinksUpdate: { count: number; resolve: (update: boolean | null) => void };
  noteHistory: { noteId: string };
  entityNotes: { kind: "host" | "database"; entity: { id: string; name: string } };
  notebook: { value: Notebook };
  apiCollection: { value: ApiCollection };
  apiFolder: { value: ApiFolder };
  /** `null` shows those available to every collection. */
  apiEnvironments: { collectionId: string | null; environmentId?: string };
  /** `collectionId` brings the requests into that collection. */
  /** `environments`: asked from the list of environments. `done` gets those that came in. */
  apiImport: { environments?: boolean; done?: (environmentIds: string[]) => void; collectionId?: string; groupId?: string | null; paths?: string[]; text?: string };
  apiExport: { collectionId: string };
  apiSpec: { collectionId: string };
  apiLink: { collectionId: string };
  apiScripts: { collectionId: string; onAllowed?: () => void };
  /** Without `value`, the tool is chosen first. */
  observeSource: { value?: ObserveSource };
  /** Without `dashboardId`, the dialog asks for the dashboard. */
  observeWidget: { value: Widget; minutes?: number };
  forgeAccount: { value?: ForgeAccount };
  forgeRenew: { account: ForgeAccount };
  /** Without `project`, the dialog asks for it. */
  forgePullNew: { account: ForgeAccount; project?: string; branch?: string };
  forgeIssueNew: { account: ForgeAccount; project?: string };
  forgeMerge: { kind: ForgeKind; detail: PullDetail; autoMerge: boolean; resolve: (action: PullAction | null) => void };
  dashboardNew: Record<string, never>;
  dashboardEdit: { value: Dashboard };
  /** Without `value`, the tool is chosen first. */
  boardAccount: { value?: BoardAccount };
  /** Which boards of the account stay at hand. */
  boardPick: { accountId: string };
  /** A move that stopped on the way. `onMoved` gets `null` when the card has to be read again. */
  boardSettings: Record<string, never>;
  boardBranch: { accountId: string; boardId: string; card: CardSummary };
  boardMove: { link: BoardLink; card: CardSummary; request: MoveRequest; stop: MoveStop; columns: BoardColumn[]; onMoved: (card: CardSummary | null) => void };
  /** `sprintId` is the one on the screen, if any. */
  boardCardNew: { link: BoardLink; board: Board; columnId?: string; sprintId: string | null; onCreated: (result: CreateResult, request: MoveRequest) => void };
}
export type DialogName = keyof DialogMap;
export interface OpenDialog<K extends DialogName = DialogName> {
  id: number;
  name: K;
  props: DialogMap[K];
}

let nextId = 1;

export const useUi = defineStore("ui", () => {
  const toasts = ref<Toast[]>([]);
  const dialogs = shallowRef<OpenDialog[]>([]);
  const paletteOpen = ref(false);
  /** `notes`: only searches the notes, and offers to create one. */
  const paletteScope = ref<"all" | "notes">("all");
  /** Asking again in the same scope closes it. */
  function togglePalette(scope: "all" | "notes" = "all") {
    paletteOpen.value = !(paletteOpen.value && paletteScope.value === scope);
    paletteScope.value = scope;
  }
  const dockOpen = ref(false);
  /** On a narrow screen the rail and the side bar come over the content, and leave when something is chosen. */
  const drawer = ref(false);
  const beside = ref(localStorage.getItem("ui.sidebar") !== "0");
  const sidebarOpen = computed(() => (compact.value ? drawer.value : beside.value));

  /** The side bar shows either hosts and databases or the notes. */
  const sidebarMode = ref<"hosts" | "notes">(localStorage.getItem("ui.sidebarMode") === "notes" ? "notes" : "hosts");
  function showSidebar(mode: "hosts" | "notes") {
    sidebarMode.value = mode;
    localStorage.setItem("ui.sidebarMode", mode);
    if (!sidebarOpen.value) toggleSidebar();
  }

  function toggleSidebar() {
    if (compact.value) return void (drawer.value = !drawer.value);
    beside.value = !beside.value;
    localStorage.setItem("ui.sidebar", beside.value ? "1" : "0");
  }

  function dismiss(id: number) {
    toasts.value = toasts.value.filter((x) => x.id !== id);
  }
  function toast(tone: Toast["tone"], title: string, body?: string, error?: AppError, action?: ToastAction) {
    const id = nextId++;
    toasts.value = [...toasts.value.slice(-3), { id, tone, title, body, error, action }];
    // Errors stay until dismissed: there is a suggested action to read.
    if (tone !== "error") setTimeout(() => dismiss(id), 4500);
    return id;
  }
  const ok = (title: string, body?: string) => toast("ok", title, body);
  const info = (title: string, body?: string) => toast("info", title, body);
  /** Shows the translated error. Cancellations came from the user and do not become a notice. */
  function fail(e: unknown) {
    const error = toAppError(e);
    if (error.code === "cancelled") return;
    toast("error", t(`errors.${error.code}.title`), t(`errors.${error.code}.action`), error);
  }

  function open<K extends DialogName>(name: K, props: DialogMap[K]): number {
    const id = nextId++;
    dialogs.value = [...dialogs.value, { id, name, props }];
    return id;
  }
  function close(id: number) {
    dialogs.value = dialogs.value.filter((d) => d.id !== id);
  }
  const confirm = (options: ConfirmOptions) =>
    new Promise<boolean>((resolve) => open("confirm", { ...options, resolve }));
  const prompt = (options: PromptOptions) =>
    new Promise<string | null>((resolve) => open("prompt", { ...options, resolve }));
  const confirmDangers = (dangers: Danger[], connection: DbConnection) =>
    new Promise<string[] | null>((resolve) => open("danger", { dangers, connection, resolve }));

  return {
    toasts,
    dialogs,
    paletteOpen,
    paletteScope,
    togglePalette,
    dockOpen,
    drawer,
    sidebarOpen,
    sidebarMode,
    showSidebar,
    toggleSidebar,
    toast,
    ok,
    info,
    fail,
    dismiss,
    open,
    close,
    confirm,
    prompt,
    confirmDangers,
  };
});

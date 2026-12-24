import { defineStore } from "pinia";
import { ref, shallowRef } from "vue";
import { t } from "@/i18n";
import type { AppError } from "@/ipc/bindings/AppError";
import type { Danger } from "@/ipc/bindings/Danger";
import type { DbConnection } from "@/ipc/bindings/DbConnection";
import type { FileRef } from "@/ipc/bindings/FileRef";
import type { Forward } from "@/ipc/bindings/Forward";
import type { Group } from "@/ipc/bindings/Group";
import type { Host } from "@/ipc/bindings/Host";
import type { Identity } from "@/ipc/bindings/Identity";
import type { ImportSource } from "@/ipc/bindings/ImportSource";
import type { Snippet } from "@/ipc/bindings/Snippet";
import { toAppError } from "@/lib/errors";

/** Botão no aviso, que é dispensado ao ser usado. */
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
  /** Exige digitar este texto. */
  typed?: string;
}
export interface PromptOptions {
  title: string;
  label: string;
  value?: string;
  hint?: string;
  password?: boolean;
  confirmLabel?: string;
  /** Seleciona só o nome, sem a extensão. */
  selectStem?: boolean;
}

/** Propriedades de cada diálogo; `resolve` existe nos que devolvem resposta. */
export interface DialogMap {
  host: { value: Host };
  group: { value: Group };
  identity: { value: Identity };
  database: { value: DbConnection };
  forward: { value: Forward };
  snippet: { value: Snippet };
  runSnippet: { snippet: Snippet; hostIds: string[] };
  sshImport: Record<string, never>;
  import: { source: ImportSource };
  confirm: ConfirmOptions & { resolve: (ok: boolean) => void };
  prompt: PromptOptions & { resolve: (value: string | null) => void };
  danger: { dangers: Danger[]; connection: DbConnection; resolve: (typed: string[] | null) => void };
  hostKeyChanged: { host: Host; error: AppError; retry?: () => void };
  pickDatabase: { file: FileRef };
  dumpRestore: { mode: "dump" | "restore"; connection: DbConnection; path?: string };
  workspaces: Record<string, never>;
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
  const dockOpen = ref(false);
  const sidebarOpen = ref(localStorage.getItem("ui.sidebar") !== "0");

  function toggleSidebar() {
    sidebarOpen.value = !sidebarOpen.value;
    localStorage.setItem("ui.sidebar", sidebarOpen.value ? "1" : "0");
  }

  function dismiss(id: number) {
    toasts.value = toasts.value.filter((x) => x.id !== id);
  }
  function toast(tone: Toast["tone"], title: string, body?: string, error?: AppError, action?: ToastAction) {
    const id = nextId++;
    toasts.value = [...toasts.value.slice(-3), { id, tone, title, body, error, action }];
    // Erros ficam até serem dispensados: há uma ação sugerida para ler.
    if (tone !== "error") setTimeout(() => dismiss(id), 4500);
    return id;
  }
  const ok = (title: string, body?: string) => toast("ok", title, body);
  const info = (title: string, body?: string) => toast("info", title, body);
  /** Mostra o erro traduzido. Cancelamentos partiram do usuário e não viram aviso. */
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
    dockOpen,
    sidebarOpen,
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

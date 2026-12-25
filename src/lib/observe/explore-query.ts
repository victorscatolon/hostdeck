/** Queries in progress and what is read once per session. */
import { openUrl } from "@tauri-apps/plugin-opener";
import { onScopeDispose, ref, shallowRef } from "vue";
import { t } from "@/i18n";
import type { AllCapabilities } from "@/ipc/bindings/AllCapabilities";
import type { AppError } from "@/ipc/bindings/AppError";
import type { CatalogItem } from "@/ipc/bindings/CatalogItem";
import type { SourceRef } from "@/ipc/bindings/SourceRef";
import { observeCapabilities, observeCatalog, opCancel } from "@/ipc/commands";
import { copyText } from "@/lib/clipboard";
import { toAppError } from "@/lib/errors";
import { newId } from "@/lib/layout";
import { useConnections } from "@/stores/connections";
import { useEntities } from "@/stores/entities";
import { useUi } from "@/stores/ui";
import { capabilitiesOf, webUrl } from "./explore";
import { sourceHost } from "./sources";

/** One query at a time: a new one cancels the previous, whose answer no longer counts. */
export function useOperation<T>() {
  const data = shallowRef<T | null>(null);
  const error = ref<AppError | null>(null);
  const busy = ref(false);
  let current: string | null = null;

  function cancel() {
    const id = current;
    current = null;
    busy.value = false;
    if (id) void opCancel(id).catch(() => undefined);
  }
  /** True when the answer is the one on screen; the previous data stays until then. Work in steps checks `alive` between them. */
  async function run(work: (opId: string, alive: () => boolean) => Promise<T>): Promise<boolean> {
    cancel();
    const id = newId();
    current = id;
    busy.value = true;
    try {
      const result = await work(id, () => current === id);
      if (current !== id) return false;
      data.value = result;
      error.value = null;
      return true;
    } catch (e) {
      if (current !== id) return false;
      const failure = toAppError(e);
      error.value = failure.code === "cancelled" ? null : failure;
      return false;
    } finally {
      if (current === id) {
        current = null;
        busy.value = false;
      }
    }
  }
  function reset() {
    cancel();
    data.value = null;
    error.value = null;
  }
  onScopeDispose(cancel);
  return { data, error, busy, run, cancel, reset };
}

const all = shallowRef<AllCapabilities | null>(null);
let loading: Promise<AllCapabilities> | null = null;
/** They only depend on the version of the app. */
export function loadCapabilities(): Promise<AllCapabilities> {
  loading ??= observeCapabilities().then(
    (found) => (all.value = found),
    (e: unknown) => {
      loading = null;
      throw e;
    },
  );
  return loading;
}
export const kindOf = (ref: SourceRef | null) => (ref?.type === "source" ? useEntities().sourceById.get(ref.sourceId)?.kind : undefined);
export const capabilitiesFor = (ref: SourceRef | null) =>
  all.value && capabilitiesOf(all.value, ref, kindOf(ref));

/** Asking for suggestions must not open an SSH connection by itself. */
export function reachable(source: SourceRef): boolean {
  const host = sourceHost(source);
  return !host || useConnections().stateOf(host) === "connected";
}

export function openWeb(url: string | null | undefined) {
  const safe = webUrl(url);
  if (safe) void openUrl(safe).catch(useUi().fail);
}
export const copy = (text: string) => copyText(text).then(() => useUi().ok(t("observe.explore.copied")), useUi().fail);
/** Grafana only forwards: each query says to which of its data sources. */
export const needsDataSource = (source: SourceRef | null) => kindOf(source) === "grafana";

type Suggestions = "services" | "environments" | "presets";
/** Options of the filters, asked for once per source. A failure only leaves them empty: any value can be typed. */
export function useCatalog() {
  const lists = { services: shallowRef<CatalogItem[]>([]), environments: shallowRef<CatalogItem[]>([]), presets: shallowRef<CatalogItem[]>([]) };
  const asked = new Map<Suggestions, string>();
  async function load(kind: Suggestions, source: SourceRef) {
    if (asked.has(kind)) return;
    const id = newId();
    asked.set(kind, id);
    try {
      const found = await observeCatalog(source, { kind, text: "", dataSource: "" }, id);
      if (asked.get(kind) === id) lists[kind].value = found;
    } catch {
      if (asked.get(kind) === id) asked.delete(kind);
    }
  }
  function clear() {
    for (const id of asked.values()) void opCancel(id).catch(() => undefined);
    asked.clear();
    for (const list of Object.values(lists)) list.value = [];
  }
  onScopeDispose(clear);
  return { ...lists, load, clear };
}

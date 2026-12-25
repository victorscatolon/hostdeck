/** Request open in a tab: what is on the screen, what is saved and the unsaved edit kept by the core. */
import { computed, effectScope, reactive, toRaw, watch } from "vue";
import type { ApiExample } from "@/ipc/bindings/ApiExample";
import type { ApiRequest } from "@/ipc/bindings/ApiRequest";
import type { ApiRequestDoc } from "@/ipc/bindings/ApiRequestDoc";
import type { AppError } from "@/ipc/bindings/AppError";
import { apiDraftSet, apiRequestGet, apiRequestSave } from "@/ipc/commands";
import { isCode, toAppError } from "@/lib/errors";
import { newApiRequest } from "./collections/defaults";
import { Conversation } from "./conversation";
import { changedFields, sameRequest } from "./equal";
import { Sending } from "./sending";
import { shortUrl } from "./url";

export type RequestSection = "params" | "auth" | "headers" | "body" | "scripts" | "settings" | "description" | "message" | "service";
export type ScriptPart = "preRequest" | "test";
const DRAFT_DELAY = 700;
const copy = (r: ApiRequest): ApiRequest => structuredClone(deepRaw(r));
/** `structuredClone` refuses proxies, also the ones inside. */
function deepRaw<T>(value: T): T {
  const raw = toRaw(value);
  if (Array.isArray(raw)) return raw.map(deepRaw) as T;
  if (typeof raw !== "object" || raw === null) return raw;
  return Object.fromEntries(Object.entries(raw).map(([k, v]) => [k, deepRaw(v as unknown)])) as T;
}
interface TabState {
  requestId: string | null;
  request: ApiRequest;
  saved: ApiRequest | null;
  revision: string | null;
  loading: boolean;
  saving: boolean;
  error: AppError | null;
  /** Saved somewhere else while there were unsaved edits here. */
  conflict: ApiRequestDoc | null;
  section: RequestSection;
  script: { part: ScriptPart; line: number | null };
  example: ApiExample | null;
}
let next = 1;

export class RequestTab {
  readonly key = next++;
  readonly sending = new Sending();
  readonly talk = new Conversation();
  readonly state;
  readonly dirty;
  private scope = effectScope(true);
  private timer: ReturnType<typeof setTimeout> | undefined;
  /** The core has a draft of this request. */
  private drafted = false;
  private gone = false;

  constructor(readonly collectionId: string, requestId: string | null, draft?: ApiRequest) {
    this.state = reactive<TabState>({
      requestId,
      request: draft ? { ...copy(draft), collectionId } : newApiRequest(collectionId),
      saved: null,
      revision: null,
      loading: requestId !== null,
      saving: false,
      error: null,
      conflict: null,
      section: draft?.kind === "grpc" ? "service" : "params",
      script: { part: "preRequest", line: null },
      example: null,
    });
    const s = this.state;
    this.dirty = this.scope.run(() => computed(() => (s.saved ? !sameRequest(s.request, s.saved) : s.requestId === null && !sameRequest(s.request, newApiRequest(collectionId)))))!;
    this.scope.run(() => watch(() => s.request, () => this.schedule(), { deep: true, flush: "sync" }));
  }

  get title() {
    const r = this.state.request;
    return r.name || shortUrl(r.url);
  }
  /** Nothing to lose nor to show: a tab just opened. */
  get blank() {
    return this.state.requestId === null && !this.dirty.value && !this.sending.state.result;
  }

  // Reading
  async load(draft?: ApiRequest) {
    const s = this.state;
    if (s.requestId === null) return;
    s.loading = true;
    s.error = null;
    try {
      const doc = await apiRequestGet(this.collectionId, s.requestId);
      if (this.gone) return;
      this.accept(doc);
      const edit = draft ?? doc.draft;
      this.drafted = doc.draft !== null;
      if (edit) s.request = { ...copy(edit), id: doc.request.id, collectionId: this.collectionId, folderId: doc.request.folderId, sort: doc.request.sort };
      if (s.request.kind !== "http" && s.section === "params") s.section = s.request.kind === "grpc" ? "service" : "message";
      if (draft) this.schedule();
    } catch (e) {
      s.error = toAppError(e);
    } finally {
      s.loading = false;
    }
  }
  private accept(doc: ApiRequestDoc) {
    const s = this.state;
    s.saved = doc.request;
    s.revision = doc.revision;
    s.request = copy(doc.request);
    s.conflict = null;
  }
  /** Something changed in the core: another device, a linked folder, the tree or this very tab. */
  async refresh() {
    const s = this.state;
    if (s.requestId === null || s.loading || s.saving) return;
    if (s.error) return this.load();
    let doc: ApiRequestDoc;
    try {
      doc = await apiRequestGet(this.collectionId, s.requestId);
    } catch (e) {
      if (this.gone || s.saving || !isCode(e, "notFound")) return;
      // Deleted: what is on the screen can still be saved as a new one.
      Object.assign(s, { requestId: null, saved: null, revision: null, conflict: null });
      s.request.id = "";
      this.drafted = false;
      return;
    }
    if (this.gone || s.saving || !s.saved || s.requestId !== doc.request.id) return;
    // Its place is not an edit.
    s.request.folderId = doc.request.folderId;
    s.request.sort = doc.request.sort;
    if (doc.revision === s.revision) return;
    if (!this.dirty.value || sameRequest(s.request, doc.request)) return this.accept(doc);
    if (!this.merge(doc)) s.conflict = doc;
  }
  /** Takes what changed there when nobody touched the same fields here. `false` when they did. */
  private merge(doc: ApiRequestDoc): boolean {
    const s = this.state;
    if (!s.saved) return false;
    const theirs = changedFields(s.saved, doc.request);
    const mine = new Set(changedFields(s.saved, s.request));
    if (theirs.some((f) => mine.has(f))) return false;
    const fresh = copy(doc.request);
    Object.assign(s.request, Object.fromEntries(theirs.map((f) => [f, fresh[f]])));
    Object.assign(s, { saved: doc.request, revision: doc.revision, conflict: null });
    return true;
  }

  // Draft
  private schedule() {
    if (this.state.requestId === null || this.state.loading) return;
    clearTimeout(this.timer);
    this.timer = setTimeout(() => void this.flush(), DRAFT_DELAY);
  }
  /** Edits that the core does not have yet, for when it can no longer be asked. */
  get pending() {
    return this.timer !== undefined && this.dirty.value;
  }
  async flush() {
    clearTimeout(this.timer);
    this.timer = undefined;
    const s = this.state;
    if (s.requestId === null || !s.saved || s.saving) return;
    const dirty = this.dirty.value;
    if (!dirty && !this.drafted) return;
    this.drafted = dirty;
    try {
      await apiDraftSet(this.collectionId, s.requestId, dirty ? copy(s.request) : null);
    } catch {
      // It stays on the screen; the next edit tries again.
      this.drafted = true;
    }
  }

  // Saving
  /** `overwrite`: the version of the conflict was seen and is not wanted. Returns `false` when there is a conflict to solve. */
  async save(overwrite = false): Promise<boolean> {
    const s = this.state;
    if (s.saving) return true;
    s.saving = true;
    clearTimeout(this.timer);
    this.timer = undefined;
    const sent = copy(s.request);
    try {
      const doc = await apiRequestSave(sent, overwrite ? null : s.revision);
      s.requestId = doc.request.id;
      s.saved = doc.request;
      s.revision = doc.revision;
      s.conflict = null;
      this.drafted = false;
      // Typing goes on during the save: only what did not change takes the saved form, with its secrets already kept.
      const typed = !sameRequest(s.request, sent);
      if (typed) {
        s.request.id = doc.request.id;
        if (JSON.stringify(s.request.auth) === JSON.stringify(sent.auth)) s.request.auth = structuredClone(doc.request.auth);
      } else s.request = copy(doc.request);
      return true;
    } catch (e) {
      if (!isCode(e, "conflict") || s.requestId === null) throw e;
      const doc = await apiRequestGet(this.collectionId, s.requestId);
      if (!this.merge(doc)) {
        s.conflict = doc;
        return false;
      }
    } finally {
      s.saving = false;
      if (this.dirty.value) this.schedule();
    }
    // Only a merge gets here.
    return this.save();
  }
  /** Keeps the other version and forgets the edits. */
  async takeOther() {
    if (this.state.conflict) this.accept(this.state.conflict);
    await this.flush();
  }
  async discard() {
    const s = this.state;
    s.request = s.saved ? copy(s.saved) : newApiRequest(this.collectionId);
    await this.flush();
  }

  dispose() {
    this.gone = true;
    void this.flush();
    this.scope.stop();
    this.sending.clear();
    this.talk.clear();
  }
}

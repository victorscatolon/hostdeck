/** One send of a tab: progress, events that arrive and the result. */
import { markRaw, reactive } from "vue";
import type { ApiCall } from "@/ipc/bindings/ApiCall";
import type { ApiPhase } from "@/ipc/bindings/ApiPhase";
import type { ApiResponse } from "@/ipc/bindings/ApiResponse";
import type { ApiResult } from "@/ipc/bindings/ApiResult";
import type { ApiSendEvent } from "@/ipc/bindings/ApiSendEvent";
import type { ApiServerEvent } from "@/ipc/bindings/ApiServerEvent";
import type { AppError } from "@/ipc/bindings/AppError";
import { apiResponseClose, apiSend, opCancel } from "@/ipc/commands";
import { toAppError } from "@/lib/errors";

/** Older ones go away, so that a stream left open does not fill the memory. */
export const MAX_EVENTS = 2000;

interface SendingState {
  running: boolean;
  cancelling: boolean;
  phase: ApiPhase;
  received: number;
  total: number | null;
  startedAt: number;
  result: ApiResult | null;
  /** There was nothing to send, or the send was cancelled. */
  error: AppError | null;
  /** Response whose events are still arriving, or that was cancelled halfway. */
  stream: ApiResponse | null;
  events: ApiServerEvent[];
  dropped: number;
}

export class Sending {
  readonly state = reactive<SendingState>({
    running: false,
    cancelling: false,
    phase: "preparing",
    received: 0,
    total: null,
    startedAt: 0,
    result: null,
    error: null,
    stream: null,
    events: [],
    dropped: 0,
  });
  private opId = "";

  async send(call: ApiCall): Promise<void> {
    const s = this.state;
    if (s.running) return;
    this.clear();
    const opId = (this.opId = crypto.randomUUID());
    Object.assign(s, { running: true, cancelling: false, phase: "preparing", startedAt: Date.now() });
    const mine = () => this.opId === opId;
    try {
      const result = await apiSend(call, opId, (e) => mine() && this.handle(e));
      // Replaced or closed while it was on its way: nobody else will free the body.
      if (!mine()) return this.free(result.response?.id);
      s.result = markRaw(result);
      s.stream = null;
    } catch (e) {
      if (mine()) s.error = toAppError(e);
    } finally {
      if (mine()) s.running = s.cancelling = false;
    }
  }
  private handle(e: ApiSendEvent) {
    const s = this.state;
    if (e.type === "phase") s.phase = e.phase;
    else if (e.type === "progress") Object.assign(s, { received: e.received, total: e.total });
    else if (e.type === "streaming") s.stream = markRaw(e.response);
    else {
      s.events.push(markRaw(e.event));
      const over = s.events.length - MAX_EVENTS;
      if (over > 0) {
        s.events.splice(0, over);
        s.dropped += over;
      }
    }
  }
  async cancel() {
    if (!this.state.running || this.state.cancelling) return;
    this.state.cancelling = true;
    try {
      await opCancel(this.opId);
    } catch (e) {
      this.state.cancelling = false;
      throw e;
    }
  }
  /** Shows a result that was already there: from the history or an example. */
  show(result: ApiResult) {
    this.clear();
    this.state.result = markRaw(result);
  }
  /** Leaves everything as before the first send. */
  clear() {
    if (this.state.running) void opCancel(this.opId).catch(() => undefined);
    this.opId = "";
    this.free(this.state.result?.response?.id);
    Object.assign(this.state, { running: false, cancelling: false, received: 0, total: null, result: null, error: null, stream: null, events: [], dropped: 0 });
  }
  private free(id: string | undefined) {
    if (id) void apiResponseClose(id).catch(() => undefined);
  }
}

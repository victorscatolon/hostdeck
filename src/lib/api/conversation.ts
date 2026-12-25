/** WebSocket or gRPC of a tab. */
import { markRaw, reactive } from "vue";
import type { ApiCall } from "@/ipc/bindings/ApiCall";
import type { ApiFailure } from "@/ipc/bindings/ApiFailure";
import type { ApiHeader } from "@/ipc/bindings/ApiHeader";
import type { ApiResponse } from "@/ipc/bindings/ApiResponse";
import type { ApiStreamEvent } from "@/ipc/bindings/ApiStreamEvent";
import type { ApiStreamMessage } from "@/ipc/bindings/ApiStreamMessage";
import type { AppError } from "@/ipc/bindings/AppError";
import { apiStreamClose, apiStreamOpen, apiStreamSend, opCancel } from "@/ipc/commands";
import { toAppError } from "@/lib/errors";

export const MAX_MESSAGES = 5000;
export interface Message extends ApiStreamMessage {
  no: number;
}

interface ConversationState {
  phase: "idle" | "opening" | "open" | "closed" | "failed";
  /** Nothing else will be sent; answers may still arrive. */
  finished: boolean;
  response: ApiResponse | null;
  messages: Message[];
  dropped: number;
  closed: { code: number; reason: string; headers: ApiHeader[]; at: number } | null;
  failure: ApiFailure | null;
  error: AppError | null;
}

export class Conversation {
  readonly state = reactive<ConversationState>({ phase: "idle", finished: false, response: null, messages: [], dropped: 0, closed: null, failure: null, error: null });
  private opId = "";
  private streamId: string | null = null;
  private next = 1;

  get live() {
    return this.state.phase === "opening" || this.state.phase === "open";
  }
  async open(call: ApiCall) {
    if (this.live) return;
    this.clear();
    const opId = (this.opId = crypto.randomUUID());
    const mine = () => this.opId === opId;
    this.state.phase = "opening";
    try {
      const id = await apiStreamOpen(call, opId, (e) => mine() && this.handle(e));
      if (!mine()) return void apiStreamClose(id, false).catch(() => undefined);
      this.streamId = id;
      // The first event may come after the answer, or everything may have ended already.
      if (this.state.phase === "opening") this.state.phase = "open";
    } catch (e) {
      if (!mine()) return;
      const error = toAppError(e);
      this.state.phase = error.code === "cancelled" ? "idle" : "failed";
      if (error.code !== "cancelled") this.state.error = error;
    }
  }
  private handle(e: ApiStreamEvent) {
    const s = this.state;
    if (e.type === "open") Object.assign(s, { phase: "open", response: markRaw(e.response) });
    else if (e.type === "message") this.add(e.message);
    else if (e.type === "closed") Object.assign(s, { phase: "closed", closed: { code: e.code, reason: e.reason, headers: e.headers, at: Date.now() } });
    else Object.assign(s, { phase: "failed", failure: e.failure });
  }
  private add(message: ApiStreamMessage) {
    const list = this.state.messages;
    list.push(markRaw({ ...message, no: this.next++ }));
    const over = list.length - MAX_MESSAGES;
    if (over > 0) {
      list.splice(0, over);
      this.state.dropped += over;
    }
  }
  async send(data: string, binary = false) {
    if (this.streamId && this.state.phase === "open") await apiStreamSend(this.streamId, data, binary);
  }
  async finish() {
    if (!this.streamId || this.state.phase !== "open") return;
    await apiStreamClose(this.streamId, true);
    this.state.finished = true;
  }
  async close() {
    if (this.state.phase === "opening") return opCancel(this.opId);
    if (this.streamId && this.state.phase === "open") await apiStreamClose(this.streamId, false);
  }
  clearMessages() {
    this.state.messages = [];
    this.state.dropped = 0;
  }
  clear() {
    if (this.live) void this.close().catch(() => undefined);
    this.opId = "";
    this.streamId = null;
    this.next = 1;
    Object.assign(this.state, { phase: "idle", finished: false, response: null, messages: [], dropped: 0, closed: null, failure: null, error: null });
  }
}

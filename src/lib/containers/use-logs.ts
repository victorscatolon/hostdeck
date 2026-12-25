/** Follows the output of a container, also through its restarts. */
import { onScopeDispose, ref, shallowRef, watch } from "vue";
import type { AppError } from "@/ipc/bindings/AppError";
import type { ContainerLogLine } from "@/ipc/bindings/ContainerLogLine";
import type { ContainerSource } from "@/ipc/bindings/ContainerSource";
import { containerLogs, opCancel } from "@/ipc/commands";
import { toAppError } from "@/lib/errors";
import { LogBuffer, TAIL, type LogChunk } from "./logs";

/** Lines arrive in many small batches; the screen follows a few times per second. */
const DRAW_EVERY = 60;
const MAX_WAIT = 10_000;

interface Target {
  source: ContainerSource;
  id: string;
  /** On screen and with the engine answering. */
  active: () => boolean;
  running: () => boolean;
}

export function useLogs({ source, id, active, running }: Target) {
  const buffer = new LogBuffer();
  const chunks = shallowRef<readonly LogChunk[]>([]);
  const received = ref(0);
  /** `ended`: the container is not running, so there is nothing to follow. */
  const phase = ref<"opening" | "live" | "ended">("opening");
  const error = shallowRef<AppError | null>(null);

  let waiting: ContainerLogLine[] = [];
  let drawing: ReturnType<typeof setTimeout> | undefined;
  let again: ReturnType<typeof setTimeout> | undefined;
  let turn = 0;
  let opId = "";
  let wait = 500;

  function draw() {
    clearTimeout(drawing);
    drawing = undefined;
    buffer.push(waiting);
    waiting = [];
    chunks.value = buffer.chunks;
    received.value = buffer.received;
  }
  function stop() {
    turn++;
    clearTimeout(again);
    if (waiting.length) draw();
    if (opId) void opCancel(opId).catch(() => undefined);
    opId = "";
  }
  function start() {
    stop();
    const mine = turn;
    const own = (opId = crypto.randomUUID());
    const since = Date.now();
    error.value = null;
    phase.value = "opening";
    buffer.resume();
    const lines = (batch: ContainerLogLine[]) => {
      if (mine !== turn) return;
      phase.value = "live";
      for (const line of batch) waiting.push(line);
      drawing ??= setTimeout(draw, DRAW_EVERY);
    };
    const ended = (e: unknown) => {
      if (mine !== turn) return;
      opId = "";
      draw();
      phase.value = "ended";
      const failure = e === null ? null : toAppError(e);
      if (failure && failure.code !== "cancelled") return void (error.value = failure);
      if (!running()) return;
      // It has already come back, or stops as soon as it starts: each time waits longer.
      wait = Date.now() - since > MAX_WAIT ? 500 : Math.min(MAX_WAIT, wait * 2);
      again = setTimeout(() => active() && start(), wait);
    };
    containerLogs(source, id, TAIL, own, lines).then(() => ended(null), ended);
  }

  watch(active, (on) => (on ? start() : stop()), { immediate: true });
  watch(running, (on) => {
    if (on && active() && phase.value === "ended") {
      wait = 500;
      start();
    }
  });
  onScopeDispose(() => {
    stop();
    clearTimeout(drawing);
  });

  function clear() {
    draw();
    buffer.clear();
    chunks.value = buffer.chunks;
  }
  return { chunks, received, phase, error, retry: start, clear };
}

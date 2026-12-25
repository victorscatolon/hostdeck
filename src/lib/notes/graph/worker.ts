import { Layout, type FromWorker, type ToWorker } from "./layout";

let layout: Layout | null = null;
let run = 0;
let animate = true;
let timer: ReturnType<typeof setTimeout> | undefined;
const post = (message: FromWorker) => postMessage(message, { transfer: [message.positions.buffer] });

function step() {
  timer = undefined;
  if (!layout) return;
  const started = performance.now();
  // Several steps when they are cheap, at most one drawing per frame.
  do layout.tick(); while (!layout.done && performance.now() - started < 8);
  post({ run, positions: layout.positions(), done: layout.done });
  if (!layout.done) timer = setTimeout(step, Math.max(0, 16 - (performance.now() - started)));
}
onmessage = ({ data }: MessageEvent<ToWorker>) => {
  if (data.type === "start") {
    clearTimeout(timer);
    timer = undefined;
    layout = new Layout(data);
    ({ run, animate } = data);
    if (animate) return step();
    layout.finish();
    return post({ run, positions: layout.positions(), done: true });
  }
  // Without animation only the dragged node moves, and the page already does that.
  if (!layout || !animate) return;
  if (data.type === "drag") layout.drag(data.node, data.x, data.y);
  else layout.drop(data.node);
  timer ??= setTimeout(step);
};

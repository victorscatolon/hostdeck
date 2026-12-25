/** Plays the sound of the remote computer. */
import type { Sound } from "./wire";

/** Delay that hides small gaps of the network. */
const JITTER = 0.08;
/** Beyond this the sound would lag behind the picture: what is too much is skipped. */
const LATEST = 0.4;

/** When to start a piece, or `null` to skip it. `next` is the end of the previous one. */
export function startAt(now: number, next: number): number | null {
  if (next < now) return now + JITTER;
  return next - now > LATEST ? null : next;
}

export class SoundPlayer {
  #context: AudioContext | null = null;
  #next = 0;
  #muted = false;

  play({ channels, rate, samples }: Sound) {
    // What the browser accepts; the rate and the channels come from the server.
    if (this.#muted || channels < 1 || channels > 8 || rate < 8000 || rate > 96_000 || !samples.length) return;
    let context = this.#context;
    if (context?.sampleRate !== rate) {
      this.close();
      // With the rate of the sound, the pieces join without clicks.
      this.#context = context = new AudioContext({ sampleRate: rate });
    }
    this.resume();
    const at = startAt(context.currentTime, this.#next);
    if (at === null) return;
    const frames = samples.length / channels;
    const buffer = context.createBuffer(channels, frames, rate);
    for (let c = 0; c < channels; c++) {
      const data = buffer.getChannelData(c);
      for (let i = 0; i < frames; i++) data[i] = samples[i * channels + c] / 32768;
    }
    const source = context.createBufferSource();
    source.buffer = buffer;
    source.connect(context.destination);
    source.start(at);
    this.#next = at + buffer.duration;
  }

  /** The browser only plays after a click or a key. */
  resume() {
    if (this.#context?.state === "suspended") void this.#context.resume().catch(() => undefined);
  }
  set muted(muted: boolean) {
    this.#muted = muted;
    if (muted) this.close();
  }
  close() {
    void this.#context?.close().catch(() => undefined);
    this.#context = null;
    this.#next = 0;
  }
}

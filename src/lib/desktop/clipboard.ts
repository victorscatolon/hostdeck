/** Shares copied text with the remote computer, without sending back what came from it. */
import { desktopClipboard } from "@/ipc/commands";
import { copyText, pasteText } from "@/lib/clipboard";

/** The keys that come after a paste wait for it, but not for a clipboard that hangs. */
const READ_LIMIT = 1000;
const same = (text: string) => text.replaceAll("\r\n", "\n");

export class SharedClipboard {
  #last: string | null = null;
  /** `allowed` is asked again after reading: the vault may have been locked in the meantime. */
  constructor(private readonly allowed: () => boolean) {}

  async send(id: string) {
    if (!this.allowed()) return;
    // Fails when what was copied is not text.
    const text = await Promise.race([pasteText().catch(() => ""), new Promise<string>((done) => setTimeout(() => done(""), READ_LIMIT))]);
    if (!text || same(text) === this.#last || !this.allowed()) return;
    await desktopClipboard(id, text);
    this.#last = same(text);
  }
  async receive(text: string) {
    this.#last = same(text);
    await copyText(text);
  }
}

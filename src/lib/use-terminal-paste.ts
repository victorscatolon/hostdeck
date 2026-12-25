/** Pasting and dropping text, images and files on a terminal. */
import type { Terminal } from "@xterm/xterm";
import { onBeforeUnmount, ref } from "vue";
import { t } from "@/i18n";
import type { ShellKind } from "@/ipc/bindings/ShellKind";
import { terminalClipboard, terminalSendFiles, type TerminalSource } from "@/ipc/commands";
import { registerPanel, type DropItem } from "@/lib/file-drag";
import { bracketed, pastedPaths } from "@/lib/terminal-paste";
import { useUi } from "@/stores/ui";

interface Target {
  leafId: string;
  term: Terminal;
  source: () => TerminalSource;
  isOpen: () => boolean;
  shell: () => ShellKind | null;
  /** Puts the text in the input editor, when it is the one being used. */
  intoEditor: (text: string) => boolean;
}

export function useTerminalPaste({ leafId, term, source, isOpen, shell, intoEditor }: Target) {
  const ui = useUi();
  /** Files on their way to the host. */
  const sending = ref(0);

  async function paste(text: string) {
    if (!text || !isOpen() || intoEditor(text)) return;
    if (term.modes.bracketedPasteMode) {
      term.paste(bracketed(text));
      return term.focus();
    }
    const lines = text.replace(/\r?\n$/, "").split(/\r?\n/);
    if (lines.length > 1 || /[\r\n]$/.test(text)) {
      const shown = lines.slice(0, 12);
      const ok = await ui.confirm({
        title: t("terminal.pasteTitle", { n: lines.length }, lines.length),
        body: t("terminal.pasteBody"),
        items: lines.length > 12 ? [...shown, t("terminal.pasteMore", { n: lines.length - 12 })] : shown,
        confirmLabel: t("terminal.paste"),
      });
      if (!ok) return term.focus();
    }
    term.paste(text);
    term.focus();
  }

  /** A container sees neither the files of this computer nor, in general, those of its host. */
  const noFiles = () => void ui.toast("error", t("containers.noFiles"), t("containers.noFilesBody"));

  /** Local files. A program on a host cannot see them, so there they are sent first. */
  async function pasteFiles(paths: string[]) {
    const to = source();
    // Neither a path of this computer nor a copy of the file makes sense on the other side.
    if (to.type === "connection") return void ui.info(t("remote.connection.noFiles"), t("remote.connection.noFilesBody"));
    if (to.type === "container") return noFiles();
    if (to.type === "ssh") {
      sending.value += paths.length;
      try {
        paths = await terminalSendFiles(to.hostId, paths);
      } finally {
        sending.value -= paths.length;
      }
    }
    await paste(pastedPaths(paths, shell()));
  }

  async function pasteClipboard() {
    if (!isOpen()) return;
    try {
      const clip = await terminalClipboard();
      if (clip.type === "text") await paste(clip.text);
      else if (clip.type === "files") await pasteFiles(clip.paths);
    } catch (e) {
      ui.fail(e);
    }
  }

  async function drop(items: DropItem[]) {
    const to = source();
    if (to.type === "container") return noFiles();
    const local = items.filter((i) => i.ref.side.type === "local").map((i) => i.ref.path);
    // What is already on the host of this terminal only needs its path.
    const here = items.flatMap(({ ref: { side, path } }) =>
      side.type === "remote" && to.type === "ssh" && side.hostId === to.hostId ? [path] : [],
    );
    if (local.length + here.length < items.length) return ui.toast("error", t("terminal.dropOtherHost"), t("terminal.dropOtherHostBody"));
    try {
      if (here.length) await paste(pastedPaths(here));
      if (local.length) await pasteFiles(local);
    } catch (e) {
      ui.fail(e);
    }
  }

  const off = registerPanel(leafId, {
    dir: () => (isOpen() && source().type !== "connection" ? { side: { type: "local" }, path: "" } : null),
    drop: (items) => void drop(items),
  });
  onBeforeUnmount(off);

  return { paste, pasteClipboard, sending };
}

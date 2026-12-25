/** Blocks of a terminal pane: which one is selected, what can be done with them and what they tell the rest of the app. */
import type { Terminal } from "@xterm/xterm";
import { computed, ref, shallowRef, type Ref } from "vue";
import { t } from "@/i18n";
import { terminalBranch } from "@/ipc/commands";
import type { BlockAction } from "@/stores/tabs";
import { useTabs } from "@/stores/tabs";
import { useTerminals } from "@/stores/terminals";
import { usePrefs } from "@/stores/prefs";
import { useUi } from "@/stores/ui";
import { BlockTracker, formatDuration, type Block } from "./blocks";
import { copyText } from "./clipboard";
import { askAttention } from "./window";

interface Target {
  leafId: string;
  term: Terminal;
  /** Session in the core, to ask about the folder. */
  session: () => string | null;
  visible: () => boolean;
  /** Types and sends a command. */
  run: (command: string) => void;
  /** Types without sending. */
  insert: (command: string) => void;
}

export function useTerminalBlocks({ leafId, term, session, visible, run, insert }: Target) {
  const ui = useUi();
  const tabs = useTabs();
  const prefs = usePrefs();
  const terminals = useTerminals();
  const blocks = shallowRef<readonly Block[]>([]);
  /** Changes with any block, whose fields are not reactive. */
  const stamp = ref(0);
  const selected: Ref<Block | null> = shallowRef(null);
  /** The shell waits for a command. */
  const ready = ref(false);

  const tracker = new BlockTracker(term, {
    changed: () => {
      blocks.value = tracker.blocks;
      stamp.value++;
      terminals.update(leafId, { running: tracker.running?.command ?? null });
      if (selected.value && !tracker.blocks.includes(selected.value)) selected.value = null;
    },
    finished: notify,
    cwd: (cwd) => {
      if (terminals.live.get(leafId)?.cwd !== cwd) terminals.update(leafId, { cwd, branch: null });
    },
    ready: (now) => {
      ready.value = now;
      // The command may have changed the branch.
      if (now) void loadBranch();
    },
  });

  async function loadBranch() {
    const id = session();
    const cwd = terminals.live.get(leafId)?.cwd;
    if (!id || !cwd || !tracker.trusted) return;
    const branch = await terminalBranch(id, cwd).catch(() => null);
    if (terminals.live.get(leafId)?.cwd === cwd) terminals.update(leafId, { branch });
  }

  /** The end of a long command that nobody was watching. */
  function notify(block: Block) {
    const limit = prefs.value.terminalNotifySeconds * 1000;
    const took = (block.finishedAt ?? 0) - block.startedAt;
    const away = !document.hasFocus();
    if (!limit || took < limit || (visible() && !away)) return;
    const failed = !!block.exitCode;
    if (!visible()) terminals.update(leafId, { attention: failed ? "failed" : "ok" });
    const command = block.command.split("\n")[0].slice(0, 120) || t("terminal.local");
    const show = () => {
      tabs.focusLeaf(leafId, true);
      scrollTo(block);
      return Promise.resolve();
    };
    ui.toast(failed ? "error" : "ok", command, t(failed ? "blocks.endedFailed" : "blocks.endedOk", { time: formatDuration(took), code: block.exitCode ?? 0 }), undefined, { label: t("blocks.show"), run: show });
    if (away) void askAttention().catch(() => undefined);
  }

  function scrollTo(block: Block) {
    term.scrollToLine(tracker.span(block).top);
    selected.value = block;
  }
  function step(by: -1 | 1) {
    const all = tracker.blocks;
    if (!all.length) return false;
    const at = selected.value ? all.indexOf(selected.value) : all.length;
    const next = at + by;
    if (next >= all.length) {
      selected.value = null;
      term.scrollToBottom();
    } else if (next >= 0) scrollTo(all[next]);
    return true;
  }
  /** The selected one, or the last that ended. */
  const target = () => selected.value ?? tracker.blocks.findLast((b) => b.finishedAt !== null) ?? null;

  function act(action: BlockAction): boolean {
    // In a full-screen program the keys belong to it.
    if (term.buffer.active.type === "alternate") return false;
    // The same with a program that draws below the prompt, except while a block is selected.
    if ((action === "previous" || action === "next") && tracker.running && !selected.value) return false;
    if (action === "previous") return step(-1);
    if (action === "next") return selected.value ? step(1) : false;
    const block = target();
    if (!block) return false;
    if (action === "bookmark") tracker.toggleBookmark(block);
    else void copyOutput(block);
    return true;
  }
  async function copyOutput(block: Block) {
    await copyText(tracker.text(block));
    ui.ok(t("blocks.outputCopied"));
  }
  /** With marks anyone can write, the command may not be what was run: it is only typed. */
  function again(block: Block) {
    selected.value = null;
    term.scrollToBottom();
    if (tracker.trusted && ready.value) run(block.command);
    else insert(block.command);
  }

  return { tracker, blocks, stamp, selected, ready, act, again, copyOutput, scrollTo, loadBranch, hasBlocks: computed(() => blocks.value.length > 0) };
}

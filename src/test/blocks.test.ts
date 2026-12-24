import { Terminal } from "@xterm/xterm";
import { describe, expect, it, vi } from "vitest";
import { BlockTracker, formatDuration, type Block } from "@/lib/blocks";
import { planCompletion, quoteFor, suggestion } from "@/lib/shell-input";
import { fileMentions } from "@/lib/terminal-links";

function setup(mark: string | null = "k") {
  const term = new Terminal({ cols: 20, rows: 8, scrollback: 30, allowProposedApi: true });
  const events = { changed: vi.fn(), finished: vi.fn<(b: Block) => void>(), cwd: vi.fn(), ready: vi.fn() };
  const tracker = new BlockTracker(term, events);
  tracker.attach(mark);
  const print = (text: string) => new Promise<void>((done) => term.write(text, done));
  const m = (kind: string) => `\x1b]633;k;${kind}\x07`;
  const run = (command: string, output: string, code = 0) => print(`${m("A")}$ ${m("B")}${command}\r\n${m(`C;${command}`)}${output}${m(`D;${code}`)}`);
  return { term, tracker, events, print, m, run };
}

describe("command blocks", () => {
  it("knows the command, its output and how it ended", async () => {
    const s = setup();
    await s.run("ls", "a.txt\r\na line longer than the width\r\n");
    await s.run("false", "", 1);
    const [ls, failed] = s.tracker.blocks;
    expect([ls.command, ls.exitCode, s.tracker.text(ls)]).toEqual(["ls", 0, "a.txt\na line longer than the width"]);
    expect([failed.command, failed.exitCode, s.tracker.text(failed)]).toEqual(["false", 1, ""]);
    expect(s.tracker.at(1)).toBe(ls);
    expect(s.tracker.at(4)).toBe(failed);
    expect(s.events.finished).toHaveBeenCalledTimes(2);
  });
  it("ignores marks printed by whoever does not know the value", async () => {
    const s = setup();
    await s.print(`${s.m("A")}$ ${s.m("B")}cat evil\r\n${s.m("C;cat evil")}`);
    await s.print("\x1b]633;x;D;0\x07\x1b]133;D;0\x07\x1b]133;A\x07\x1b]633;x;cwd;\\\\evil\\share\x07\x1b]7;file://evil/share\x07");
    expect(s.tracker.running?.command).toBe("cat evil");
    expect(s.events.cwd).not.toHaveBeenCalled();
    expect(s.tracker.blocks).toHaveLength(1);
  });
  it("reads the command from the screen with the common marks, without trusting them", async () => {
    const s = setup(null);
    await s.print("\x1b]133;A\x07$ \x1b]133;B\x07echo 1234567890 1234567890\r\n\x1b]133;C\x07out\r\n\x1b]133;D;3\x07");
    expect(s.tracker.trusted).toBe(false);
    expect([s.tracker.blocks[0].command, s.tracker.blocks[0].exitCode]).toEqual(["echo 1234567890 1234567890", 3]);
  });
  it("Enter alone makes no block, and line breaks survive", async () => {
    const s = setup();
    await s.print(`${s.m("A")}$ ${s.m("B")}\r\n${s.m("A")}$ ${s.m("B")}`);
    expect(s.tracker.blocks).toHaveLength(0);
    await s.print(`x\r\n${s.m(String.raw`C;a\nb \\n`)}`);
    expect(s.tracker.blocks[0].command).toBe("a\nb \\n");
  });
  it("forgets what left the scrollback or was cleared, but not the command still running", async () => {
    const s = setup();
    await s.run("old", "x\r\n");
    await s.run("big", "y\r\n".repeat(60));
    expect(s.tracker.blocks.map((b) => b.command)).toEqual(["old", "big"]);
    await s.print(`${s.m("A")}$ ${s.m("B")}next\r\n${s.m("C;next")}`);
    expect(s.tracker.blocks.map((b) => b.command)).toEqual(["big", "next"]);
    expect(s.tracker.span(s.tracker.blocks[0]).top).toBe(0);
    await s.print(`${s.m("D;0")}\x1b[H\x1b[2J\x1b[3J`);
    expect(s.tracker.blocks).toHaveLength(0);
  });
  it("a full-screen program does not disturb the block it runs in", async () => {
    const s = setup();
    await s.print(`${s.m("A")}$ ${s.m("B")}vim\r\n${s.m("C;vim")}\x1b[?1049h${s.m("A")}\x1b[2Jtext\x1b[?1049l${s.m("D;0")}`);
    expect(s.tracker.blocks.map((b) => [b.command, b.exitCode])).toEqual([["vim", 0]]);
  });
  it("writes durations", () => {
    expect([850, 2345, 42_000, 250_000, 3_900_000].map(formatDuration)).toEqual(["850 ms", "2.3 s", "42 s", "4 min 10 s", "1 h 5 min"]);
  });
});

describe("files in the output", () => {
  const found = (text: string) => fileMentions(text).map((m) => [m.path, m.line]);
  it("finds paths with and without a line", () => {
    expect(found("error at src/lib/a.ts:10:5")).toEqual([["src/lib/a.ts", 10]]);
    expect(found(String.raw`C:\x\Program.cs(12,3): warning`)).toEqual([[String.raw`C:\x\Program.cs`, 12]]);
    expect(found('  File "/home/a b/run.py", line 7, in main')).toEqual([["/home/a b/run.py", 7]]);
    expect(found("--> crates/core/src/lib.rs:3:1")).toEqual([["crates/core/src/lib.rs", 3]]);
  });
  it("leaves addresses and versions alone", () => {
    expect(found("see https://example.com/a/b.html now")).toEqual([]);
    expect(found("v1.2.3 in 4.5s")).toEqual([]);
  });
  it("gives the position to underline", () => {
    const text = "at src/a.ts:3";
    const [m] = fileMentions(text);
    expect(text.slice(m.start, m.end)).toBe("src/a.ts:3");
  });
});

describe("input editor", () => {
  it("knows what each position expects", () => {
    expect(planCompletion("gi", "bash")).toMatchObject({ fixed: ["git"], ask: ["command"] });
    expect(planCompletion("git che", "bash").fixed).toEqual(["checkout", "cherry-pick"]);
    expect(planCompletion("git checkout ma", "bash").ask).toEqual(["branch", "path"]);
    expect(planCompletion("ls && cd s", "bash")).toMatchObject({ word: { text: "s", from: 9 }, ask: ["folder"] });
    expect(planCompletion('type "my no', "cmd")).toMatchObject({ word: { text: "my no", from: 5 }, ask: ["path"] });
    expect(planCompletion("sudo docker compose u", "bash").fixed).toEqual(["up"]);
    expect(planCompletion("./scr", "bash").ask).toEqual(["path"]);
  });
  it("quotes as each shell needs", () => {
    expect(quoteFor("bash", "src/a.ts")).toBe("src/a.ts");
    expect(quoteFor("bash", "it's/")).toBe(String.raw`'it'\''s/'`);
    expect(quoteFor("wsl", "~/my notes/")).toBe("~/'my notes/'");
    expect(quoteFor("powerShell", "it's $x")).toBe("'it''s $x'");
    expect(quoteFor("cmd", "my notes\\")).toBe('"my notes\\"');
  });
  it("suggests the most recent command that continues what was typed", () => {
    const history = ["git status", "git stash pop"];
    expect(suggestion("git sta", history)).toBe("tus");
    expect(suggestion("git stash", history)).toBe(" pop");
    expect([suggestion("", history), suggestion("git status", history), suggestion("a\nb", history)]).toEqual(["", "", ""]);
  });
});

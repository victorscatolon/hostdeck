import { Terminal } from "@xterm/xterm";
import { describe, expect, it } from "vitest";
import { CommandTracker } from "@/lib/command-tracker";

function shell(cols = 40) {
  const term = new Terminal({ cols, rows: 6, allowProposedApi: true });
  const found: string[] = [];
  const tracker = new CommandTracker(term, (c) => found.push(c));
  const print = (text: string) => new Promise<void>((done) => term.write(text, done));
  return {
    found,
    tracker,
    print,
    async type(text: string, echo = text) {
      tracker.input(text);
      await print(echo);
    },
    async enter(output = "") {
      tracker.input("\r");
      await print(`\r\n${output}`);
    },
  };
}

describe("command history", () => {
  it("leaves out only the line that got a secret", async () => {
    const s = shell();
    await s.print("$ ");
    await s.type("export T=");
    s.tracker.hide();
    await s.print("abc");
    await s.enter("$ ");
    await s.type("ls");
    await s.enter("$ ");
    expect(s.found).toEqual(["ls"]);
  });
  it("reads what the shell shows, not what was typed", async () => {
    const s = shell();
    await s.print("me@web:~$ ");
    await s.type("systemctl sta\t", "systemctl status");
    await s.enter("ok\r\nme@web:~$ ");
    // Arrow up: the shell writes the previous command by itself.
    await s.type("\x1b[A", "systemctl status");
    await s.enter("me@web:~$ ");
    expect(s.found).toEqual(["systemctl status", "systemctl status"]);
  });
  it("never sees what is not echoed", async () => {
    const s = shell();
    await s.print("$ ");
    await s.type("sudo ls");
    await s.enter("[sudo] password for me: ");
    await s.type("hunter2", "");
    await s.enter("$ ");
    await s.type(" secret");
    await s.enter("$ ");
    expect(s.found).toEqual(["sudo ls"]);
  });
  it("joins wrapped lines, even with the echo arriving after Enter", async () => {
    const s = shell(20);
    await s.print("$ ");
    const long = "echo abcdefghijklmnopqrstuvwxyz 0123456789 end";
    s.tracker.input(long);
    s.tracker.input("\r");
    await s.print(`${long}\r\nabc\r\n$ `);
    expect(s.found).toEqual([long]);
  });
  it("ignores Ctrl+C, full screen programs, input of a running program and automatic answers", async () => {
    const s = shell();
    await s.print("$ ");
    await s.type("rm -rf x");
    await s.type("\x03", "^C\r\n$ ");
    s.tracker.input("\x1b[2;3R");
    await s.type("vim");
    await s.enter("\x1b[?1049h");
    await s.type("ihello");
    await s.enter();
    await s.print("\x1b[?1049l$ ");
    await s.type("cat");
    await s.enter();
    await s.type("some input");
    await s.enter();
    expect(s.found).toEqual(["vim", "cat"]);
  });
  it("keeps a pasted block together and drops the prompt on the right", async () => {
    const s = shell();
    await s.print("$ ");
    await s.type("\x1b[200~for i in 1 2\rdo echo $i\rdone\x1b[201~", "for i in 1 2\r\ndo echo $i\r\ndone");
    await s.enter("1\r\n2\r\n");
    await s.print(`$ ${" ".repeat(31)}14:32\x1b[3G`);
    await s.type("uptime");
    await s.enter();
    expect(s.found).toEqual(["for i in 1 2\ndo echo $i\ndone", "uptime"]);
  });
});

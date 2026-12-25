import { describe, expect, it } from "vitest";
import { bracketed, pastedPaths, quotePath } from "@/lib/terminal-paste";

describe("paths pasted in a terminal", () => {
  it.each([
    [String.raw`C:\Users\ana\shot.png`, String.raw`C:\Users\ana\shot.png`],
    [String.raw`C:\Users\Ana Maria\shot.png`, String.raw`"C:\Users\Ana Maria\shot.png"`],
    [String.raw`C:\a & b\c.png`, String.raw`"C:\a & b\c.png"`],
    [String.raw`C:\$(calc)\it's.png`, String.raw`'C:\$(calc)\it''s.png'`],
    [String.raw`\\server\share\a b.png`, String.raw`"\\server\share\a b.png"`],
    ["/home/ana/ação.png", "/home/ana/ação.png"],
    ["/home/ana/it's $(x).png", String.raw`'/home/ana/it'\''s $(x).png'`],
    ["-rf", "-rf"],
  ])("%s", (path, expected) => expect(quotePath(path)).toBe(expected));

  it("separates several and leaves out names that could run something", () => {
    expect(pastedPaths(["/a/b", "/a/c d", "/a/x\nrm y", ""])).toBe("/a/b '/a/c d'");
  });

  it("the text cannot end the bracketed paste", () => {
    expect(bracketed("a\x1b[201~\rrm -rf x")).toBe("a[201~\rrm -rf x");
    expect(bracketed("a\x1b[20\x1b[201~1~b")).not.toContain("\x1b");
  });
});

import { describe, expect, it } from "vitest";
import { diffLines, merge3 } from "@/lib/notes/merge";

const apply = (a: string[], edits: ReturnType<typeof diffLines>) => {
  const out: string[] = [];
  let at = 0;
  for (const e of edits) {
    expect(e.start).toBeGreaterThanOrEqual(at);
    out.push(...a.slice(at, e.start), ...e.lines);
    at = e.end;
  }
  return [...out, ...a.slice(at)];
};
/** Deterministic, so that a failure can be repeated. */
const random = (seed: number) => () => {
  seed = (seed * 1103515245 + 12345) % 2147483648;
  return seed / 2147483648;
};

describe("diffLines", () => {
  it("finds the smallest change", () => {
    expect(diffLines(["a", "b", "c", "d"], ["a", "x", "c", "d", "e"])).toEqual([
      { start: 1, end: 2, lines: ["x"] },
      { start: 4, end: 4, lines: ["e"] },
    ]);
    expect(diffLines(["a"], ["a"])).toEqual([]);
    expect(diffLines([], ["a"])).toEqual([{ start: 0, end: 0, lines: ["a"] }]);
  });
  it("always rebuilds the new text", () => {
    const next = random(7);
    const some = () => Array.from({ length: Math.floor(next() * 14) }, () => "abcd"[Math.floor(next() * 4)]);
    for (let i = 0; i < 2000; i++) {
      const [a, b] = [some(), some()];
      expect(apply(a, diffLines(a, b))).toEqual(b);
    }
  });
  it("gives up the detail when almost everything changed", () => {
    const a = Array.from({ length: 6000 }, (_, i) => `a${i}`);
    const b = Array.from({ length: 6000 }, (_, i) => `b${i}`);
    expect(diffLines(a, b)).toEqual([{ start: 0, end: 6000, lines: b }]);
  });
});

describe("merge3", () => {
  const base = "one\ntwo\nthree\nfour\nfive";
  it("joins changes on different lines", () => {
    expect(merge3(base, "ONE\ntwo\nthree\nfour\nfive", "one\ntwo\nthree\nfour\nfive\nsix")).toBe("ONE\ntwo\nthree\nfour\nfive\nsix");
    expect(merge3(base, "one\nthree\nfour\nfive", "one\ntwo\nthree\nFOUR\nfive")).toBe("one\nthree\nFOUR\nfive");
  });
  it("takes the side that changed and accepts equal changes once", () => {
    expect(merge3(base, base, "x")).toBe("x");
    expect(merge3(base, "x", base)).toBe("x");
    expect(merge3(base, "one\nTWO\nthree\nfour\nfive", "one\nTWO\nthree\nfour\nFIVE")).toBe("one\nTWO\nthree\nfour\nFIVE");
  });
  it("refuses different changes on the same lines", () => {
    expect(merge3(base, base.replace("two", "2"), base.replace("two", "II"))).toBeNull();
    expect(merge3(base, `${base}\nmine`, `${base}\ntheirs`)).toBeNull();
    expect(merge3(base, "one\nfive", base.replace("three", "3"))).toBeNull();
    expect(merge3(base, "one\nfive", base.replace("three", "three\nnew"))).toBeNull();
  });
  it("keeps Windows line endings", () => {
    expect(merge3("a\r\nb\r\nc\r\n", "A\r\nb\r\nc\r\n", "a\r\nb\r\nC\r\n")).toBe("A\r\nb\r\nC\r\n");
  });
  it("gives the same answer whichever side is ours", () => {
    const next = random(3);
    const edit = (lines: string[]) => lines.flatMap((l) => (next() < 0.12 ? [] : next() < 0.12 ? [l, `n${Math.floor(next() * 3)}`] : next() < 0.1 ? [l.toUpperCase()] : [l]));
    let merged = 0;
    for (let i = 0; i < 2000; i++) {
      const b = Array.from({ length: 10 }, (_, n) => `l${n % 6}`);
      const [m, t] = [edit(b).join("\n"), edit(b).join("\n")];
      const one = merge3(b.join("\n"), m, t);
      expect(merge3(b.join("\n"), t, m)).toBe(one);
      if (one !== null) merged++;
    }
    expect(merged).toBeGreaterThan(200);
  });
});

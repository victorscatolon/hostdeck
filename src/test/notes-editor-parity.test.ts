import { describe, expect, it } from "vitest";
import { isTagName } from "@/lib/notes/markdown/grammar";
import { normalizeEol, scanNote } from "@/lib/notes/markdown/scan";

/** Written for the index of the core: both parsers must find the same things (ADR 0072). */
interface Expected {
  links: { embed: boolean; line: number; raw: string; target: string }[];
  headings: { level: number; line: number; text: string }[];
  blocks: { id: string; line: number }[];
  tags: string[];
  tasks: boolean[];
}
const texts = import.meta.glob<string>("../../crates/notes/tests/fixtures/*.md", { query: "?raw", import: "default", eager: true });
const answers = import.meta.glob<Expected>("../../crates/notes/tests/fixtures/*.json", { import: "default", eager: true });
const cases = Object.entries(texts).filter(([file]) => file.replace(/md$/, "json") in answers);

describe("parity with the core", () => {
  it("has fixtures", () => expect(cases.length).toBeGreaterThan(5));
  it.each(cases)("%s", (file, raw) => {
    const text = normalizeEol(raw);
    const expected = answers[file.replace(/md$/, "json")];
    const scan = scanNote(text);
    const lineOf = (at: number) => text.slice(0, at).split("\n").length;
    expect(scan.links.map((l) => ({ target: l.target, embed: l.embed, line: lineOf(l.from) }))).toEqual(expected.links.map(({ target, embed, line }) => ({ target, embed, line })));
    expect(scan.headings.map((h) => ({ level: h.level, line: h.line, text: h.raw }))).toEqual(expected.headings);
    expect(scan.blocks.map((b) => ({ id: b.id, line: b.line }))).toEqual(expected.blocks);
    expect(scan.tags).toEqual(expected.tags);
    expect(scan.tasks).toEqual(expected.tasks);
    expect(expected.tags.every(isTagName)).toBe(true);
  });
});

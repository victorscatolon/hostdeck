import { describe, expect, it } from "vitest";
import { formatMoment } from "@/lib/notes/dates";
import { fillTemplate, mergeProperties, splitProperties } from "@/lib/notes/templates";

const date = new Date(2026, 0, 5, 14, 7, 9);

describe("formatMoment", () => {
  it.each([
    ["YYYY-MM-DD", "2026-01-05"],
    ["YY M D", "26 1 5"],
    ["dddd, MMMM Do", "Monday, January 5th"],
    ["ddd dd d MMM", "Mon Mo 1 Jan"],
    ["HH:mm:ss H h hh A a", "14:07:09 14 2 02 PM pm"],
    ["GGGG-[W]WW", "2026-W02"],
    ["gggg ww", "2026 02"],
    ["Q", "1"],
    ["[Daily] YYYY/MM/[Day] DD", "Daily 2026/01/Day 05"],
    ["DDD DDDD", "5 005"],
  ])("%s", (format, expected) => expect(formatMoment(date, format, "en")).toBe(expected));
  it("uses the language of the app", () => {
    expect(formatMoment(date, "dddd, D [de] MMMM", "pt-BR")).toBe("segunda-feira, 5 de janeiro");
    expect(formatMoment(date, "ddd MMM Do", "pt-BR")).toBe("seg jan 5º");
  });
  it("gives the week of the year at its ends", () => {
    expect(formatMoment(new Date(2027, 0, 1), "GGGG-WW gggg-ww", "en")).toBe("2026-53 2027-01");
    expect(formatMoment(new Date(2024, 11, 30), "GGGG-WW", "en")).toBe("2025-01");
    expect(formatMoment(new Date(2026, 0, 3), "gggg-ww", "en")).toBe("2026-01");
  });
  it("names the ordinals", () => {
    expect([1, 2, 3, 4, 11, 12, 13, 21, 22, 23, 31].map((d) => formatMoment(new Date(2026, 0, d), "Do", "en")).join(" ")).toBe("1st 2nd 3rd 4th 11th 12th 13th 21st 22nd 23rd 31st");
  });
  it("gives the seconds since 1970", () => expect(formatMoment(date, "X", "en")).toBe(String(date.getTime() / 1000)));
});

describe("templates", () => {
  const context = { title: "Server $& 1", date, locale: "en" };
  it("fills the variables and leaves the others alone", () => {
    expect(fillTemplate("# {{title}}\n{{date}} {{time}} {{date:dddd}} {{ time:h A }} {{other}}", context)).toBe("# Server $& 1\n2026-01-05 14:07 Monday 2 PM {{other}}");
  });
  it("separates the properties from the text", () => {
    expect(splitProperties("---\na: 1\n---\nx")).toEqual({ yaml: "a: 1", content: "x" });
    expect(splitProperties("---\n---\nx")).toEqual({ yaml: "", content: "x" });
    expect(splitProperties("text\n---\na\n---")).toEqual({ yaml: null, content: "text\n---\na\n---" });
  });
  it("adds what the note lacks, joins lists and keeps its values", () => {
    expect(mergeProperties("---\n# mine\nstatus: open\ntags:\n  - a\nempty:\n---\nBody", "---\nstatus: new\ntags:\n  - a\n  - b\nempty: 1\nowner: me\n---\nT")).toBe(
      "---\n# mine\nstatus: open\ntags:\n  - a\n  - b\nempty: 1\nowner: me\n---\nBody",
    );
    expect(mergeProperties("Body", "---\na: 1\n---\nT")).toBe("---\na: 1\n---\nBody");
    expect(mergeProperties("Body", "T")).toBe("Body");
  });
  it("does not touch properties it cannot read", () => {
    const broken = "---\na: [1\n---\nBody";
    expect(mergeProperties(broken, "---\nb: 1\n---\n")).toBe(broken);
  });
});

import { describe, expect, it } from "vitest";
import en from "@/i18n/en";
import { IMPORT_AREAS, IMPORT_SOURCES, importGroups } from "@/lib/import-sources";
import { NAV_PAGES } from "@/lib/nav";
import { NOTE_SIZE, noteFont, noteSizeFor } from "@/lib/notes/text-size";
import { ICONS } from "@/lib/pane-info";
import css from "@/styles/tokens.css?raw";

describe("colours", () => {
  // `main.css` removes the palette of Tailwind, so `bg-black/45` compiles to nothing and nobody notices.
  it("only uses the ones of the tokens", () => {
    const files = import.meta.glob<string>(["../**/*.vue", "../**/*.ts", "!../test/**"], { query: "?raw", import: "default", eager: true });
    const palette = /\b(?:bg|text|border|ring|fill|stroke|outline|from|to)-(?:black|white|(?:gray|slate|zinc|neutral|red|orange|amber|yellow|green|teal|cyan|blue|indigo|purple|pink)-\d{2,3})\b/;
    expect(Object.keys(files).length).toBeGreaterThan(100);
    expect(Object.entries(files).filter(([, text]) => palette.test(text)).map(([name]) => name)).toEqual([]);
  });
  it("dims the page behind a dialog in every theme", () => {
    expect(css.match(/--scrim:/g)).toHaveLength(css.match(/--bg:/g)!.length);
  });
});

describe("navigation", () => {
  it("has every page once", () => expect([...NAV_PAGES].sort()).toEqual(Object.keys(ICONS).sort()));
});

describe("import", () => {
  it("has every source in one area, with its texts", () => {
    expect(new Set(IMPORT_SOURCES.map((s) => s.id)).size).toBe(IMPORT_SOURCES.length);
    expect(importGroups().flatMap((g) => g.sources)).toHaveLength(IMPORT_SOURCES.length);
    for (const { id } of IMPORT_SOURCES) expect(en.import[id].hint, id).toBeTruthy();
    for (const area of IMPORT_AREAS) expect(importGroups([area])[0].sources.length, area).toBeGreaterThan(0);
  });
});

describe("text of the notes", () => {
  it("follows the keys of a browser and stops at the limits", () => {
    expect([noteSizeFor("=", 14), noteSizeFor("+", 14), noteSizeFor("-", 14), noteSizeFor("0", 20)]).toEqual([15, 15, 13, 14]);
    expect([noteSizeFor("+", NOTE_SIZE.max), noteSizeFor("-", NOTE_SIZE.min)]).toEqual([NOTE_SIZE.max, NOTE_SIZE.min]);
    expect(noteSizeFor("b", 14)).toBeNull();
  });
  it("falls back to the font of the app and does not let the name out of the quotes", () => {
    expect(noteFont(" ")).toBe("var(--font-sans)");
    expect(noteFont('Georgia"; color: red')).toBe('"Georgia color: red", var(--font-sans)');
  });
});

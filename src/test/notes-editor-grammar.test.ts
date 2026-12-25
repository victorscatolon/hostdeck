import { describe, expect, it } from "vitest";
import { frontmatterRange, isTagName, parseNote } from "@/lib/notes/markdown/grammar";

/** Nodes with one of these names, as `Name:text`. */
function find(text: string, ...names: string[]) {
  const out: string[] = [];
  parseNote(text).iterate({ enter: (n) => {
    if (names.includes(n.name)) out.push(`${n.name}:${text.slice(n.from, n.to)}`);
  } });
  return out;
}

describe("Obsidian syntax", () => {
  it("reads links and embeds, also with an escaped bar in a table", () => {
    expect(find("a [[Note#Part|name]] b ![[img.png|300x200]]", "WikiLink", "WikiEmbed", "WikiTarget", "WikiAlias")).toEqual([
      "WikiLink:[[Note#Part|name]]", "WikiTarget:Note#Part", "WikiAlias:name", "WikiEmbed:![[img.png|300x200]]", "WikiTarget:img.png", "WikiAlias:300x200",
    ]);
    expect(find("|a|b|\n|-|-|\n|[[x\\|y]]|c|", "WikiTarget", "WikiAlias")).toEqual(["WikiTarget:x", "WikiAlias:y"]);
    expect(find("`[[x]]` \\[[y]] [[]] [[ ]]\n\n```\n[[z]]\n```", "WikiLink")).toEqual([]);
  });
  it("reads tags only where Obsidian does", () => {
    expect(find("#a/b x#no #123 #y1984 (#no) #ação-1, `#no` \\#no\n\n# Title #t", "NoteTag")).toEqual(["NoteTag:#a/b", "NoteTag:#y1984", "NoteTag:#ação-1", "NoteTag:#t"]);
    expect(isTagName("2026")).toBe(false);
    expect(isTagName("a b")).toBe(false);
  });
  it("reads block ids only at the end of a block", () => {
    expect(find("text ^abc-1\n\n- item ^two\n\na ^no b\n\n^alone", "BlockId")).toEqual(["BlockId:^abc-1", "BlockId:^two", "BlockId:^alone"]);
  });
  it("reads comments, in the line and in blocks", () => {
    expect(find("a %%[[x]]%% b\n\n%%\n[[y]]\n\n#t\n%%\n\n[[z]]", "NoteComment", "NoteCommentBlock", "WikiLink", "NoteTag")).toEqual(["NoteComment:%%[[x]]%%", "NoteCommentBlock:%%\n[[y]]\n\n#t\n%%", "WikiLink:[[z]]"]);
  });
  it("reads math, and leaves prices alone", () => {
    expect(find("$a_b$ and $$c$$, costs $5 and $10, $ x $", "InlineMath")).toEqual(["InlineMath:$a_b$", "InlineMath:$$c$$"]);
    expect(find("text\n$$\na\n\nb\n$$\nafter\n\n$$x$$", "BlockMath")).toEqual(["BlockMath:$$\na\n\nb\n$$", "BlockMath:$$x$$"]);
  });
  it("reads highlights, footnotes and callouts", () => {
    expect(find("==a *b*== a == b", "Highlight")).toEqual(["Highlight:==a *b*=="]);
    expect(find("x[^1] y^[in [l](u) *e*]\n\n[^1]: text\n  more\n\n  second\n\nout", "FootnoteRef", "InlineFootnote", "FootnoteDefinition")).toEqual(["FootnoteRef:[^1]", "InlineFootnote:^[in [l](u) *e*]", "FootnoteDefinition:[^1]: text\n  more\n\n  second"]);
    expect(find("> [!note]- Title\n> text", "CalloutMark", "Blockquote")).toEqual(["Blockquote:> [!note]- Title\n> text", "CalloutMark:[!note]-"]);
  });
  it("reads properties only at the top and only when closed", () => {
    expect(find("---\na: 1\n---\ntext", "Frontmatter")).toEqual(["Frontmatter:---\na: 1\n---"]);
    expect(find("---\na: 1\n", "Frontmatter")).toEqual([]);
    expect(find("\n---\na: 1\n---", "Frontmatter")).toEqual([]);
    expect(frontmatterRange("---\r\na: 1\r\n---\r\n")).toBe(14);
    expect(frontmatterRange("---\n---")).toBe(7);
  });
});

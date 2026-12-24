# 0072: Markdown read by the editor and by the core

**Context.** The editor needs a tree that is updated on each key; the index needs links, tags and headings of every note, without
the WebView.

**Decision.** The interface uses CodeMirror with the Lezer grammar, extended with Obsidian's syntax. Live preview is made of
decorations over the visible lines, and the reading mode is drawn from the same tree, creating elements instead of HTML
text. The core uses `pulldown-cmark`, which understands `[[links]]`. Tags, block ids and comments are ours on both sides.

**Consequences.** Two parsers can disagree, so both are tested against the same set of example files. In the prototype, a key
took 1.5 ms (p50) and 3.4 ms (p99) in a 1 MB note, and links inside code were not indexed. Remote images stay blocked by
the CSP (ADR 0054); the note shows a button that opens them in the browser.

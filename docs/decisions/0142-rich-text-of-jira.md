# 0142: Rich text of Jira as Markdown, only when nothing is lost

**Context.** Jira keeps descriptions and comments in a document format of its own (ADF), with panels, colours, media and macros that
Markdown does not have. Saving an edited text could silently remove them.

**Decision.** The interface only knows Markdown. When reading, the text is converted to Markdown and back, and compared with the
original after removing what has no visible meaning. If they differ, the text is shown but cannot be edited. We did not keep a list of
the formats that are safe: it would be wrong as soon as Atlassian adds one.

A mention is written as `[@Name](mention:account)`. A single line break is kept as a break, unlike in CommonMark. Addresses that are
not `http`, `https` or `mailto` become plain text.

**Consequences.** Some texts can only be edited in Jira, even if the difference is small. New comments are not affected. The same rule
serves any other tool with rich text.

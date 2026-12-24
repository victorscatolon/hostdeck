# 0043: Our own lexer and conservative analysis

**Context.** Splitting scripts and finding dangerous statements requires reading the text as the server does. `sqlparser`
diverges on escapes, nested comments and `/*! ... */`, and does not accept all valid SQL.

**Decisions**
- A small lexer follows the rules of each database, including the session's `sql_mode` and `standard_conforming_strings`.
- `sqlparser` receives the text already without comments and with neutral literals. What it does not understand goes through
  a token-based reading; what is left is `unparsed`, which requires confirmation only in production.
- A WHERE that is constant, or does not depend on the row, counts as absent.
- If the script itself changes the lexing (`SET sql_mode`), the following statements are reanalysed on the spot.

**Consequence.** There may be extra confirmations. DML hidden in called functions and procedures is not seen.

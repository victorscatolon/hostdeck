# 0140: One contract for the boards of other tools

**Context.** Jira, Azure DevOps and Trello have boards with the same idea and very different rules: a column is a set of statuses, a
field of the card or a list. The interface has to show several accounts side by side and act on them in the same way.

**Decision.** Each tool is a module of `crates/boards` that implements `BoardProvider`, and `capabilities` says what it offers, as in
[ADR 0100](0100-one-contract-for-every-source.md). Unlike the observability sources, a board is written to, so:

- an edit changes one field at a time and carries the revision of the card on the screen, where the tool can refuse an old one;
- a write is never repeated by itself: without an answer, the card is read again;
- creating a card is reported apart from taking it to the sprint and to the column. The card exists even if the rest fails, and the
  move goes on from where it stopped, without creating another.

Access is by a token the user creates. The OAuth of Jira needs a secret of the app, which an installed open source program cannot
keep. `BoardAccount` and `BoardLink` are records that sync; the token is a separate secret, and cards are only kept in memory.

**Consequences.** What only one tool has does not appear, except for what `capabilities` covers. Tokens expire and have to be
replaced by the user, and an organization can forbid them, which leaves the account without access.

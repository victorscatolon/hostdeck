# 0045: Row editing

**Context.** An edit must neither reach another row nor be half applied.

**Decisions**
- Editable only when a simple SELECT from one table brings the primary or non-null unique key, and the columns are
  themselves.
- The preview is the very SQL that runs. Each command has to affect 1 row; otherwise everything is rolled back. In MySQL the
  count of matched rows is used, so writing the current value counts as 1.
- Inside a user transaction, a savepoint is used, and the COMMIT remains theirs.
- In MySQL strict mode is turned on during the edit: a value that is too long is an error, not a truncation.

**Consequence.** Two sessions editing the same cell do not detect each other (the last one wins); only a removed row or one
with a changed key becomes a conflict. Tables without transactions (MyISAM) accept one change at a time.

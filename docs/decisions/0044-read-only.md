# 0044: Read-only in two layers

**Context.** The servers' read modes can be turned off by a `SET` or by a function.

**Decisions**
- Before sending, only what is in a list of read statements goes through.
- The session is opened in read mode, which is reasserted before each statement. That way, a function that turns it off does
  not affect the next statement, and within the same transaction the server refuses the change.
- In SQLite the file is opened read-only.

**Consequence.** One or two extra round trips to the server per statement. It is protection against mistakes: against a
malicious user, the guarantee is the privileges of the database account.

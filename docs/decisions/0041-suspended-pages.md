# 0041: Pages suspend the stream

**Context.** Rerunning with `LIMIT/OFFSET` changes the result and does not work for every SQL; keeping everything exhausts
the memory.

**Decisions**
- When the page fills up, reading the stream stops. `PageEnd` is only emitted when there really is another row.
- A new operation in the tab ends the idle result. It also expires: 10 min, or 60 s in SQLite, where it blocks other writers.
- In Postgres, inside a transaction, `DECLARE CURSOR` + `FETCH` is used: ending a `SELECT` by cancellation would abort the
  user's transaction.
- In scripts, only the last statement waits for the next page; the earlier ones are cut at the first.

**Consequence.** An idle result holds a snapshot and locks on the server until it is resumed, ended or expires.

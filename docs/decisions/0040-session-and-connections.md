# 0040: Database session with a dedicated connection and a helper one

**Context.** Transactions, `SET` and temporary tables belong to the connection; the tree and the cancellation cannot wait
for the user's query.

**Decisions**
- Each tab has one connection only for the user and another, opened when needed, for the catalog and cancellation.
- Cancelling means asking the server (`KILL QUERY`, `pg_cancel_backend`, `progress_handler` in SQLite) and waiting for the
  stream to end. The request is repeated every 500 ms: one that arrives before the statement is ignored by the server.
- A lost connection becomes a `network` error and the next execution opens another. If there was session state and the loss
  is only noticed after being idle, the first execution fails with the warning, instead of running outside the expected
  transaction.

**Consequence.** Two connections per tab on the server. Interrupting with `pg_cancel_backend` depends on talking to the same
server: behind a pgbouncer it may not work, and then the connection is discarded.

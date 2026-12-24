# 0042: Values in the server's text

**Context.** Decoding to Rust types loses precision or fails (BIGINT UNSIGNED, long DECIMAL, `infinity`, zero dates).

**Decisions**
- `raw_sql` uses the text protocol and the cells are the server's bytes. Binary becomes `0x..`; so do bytes that are not
  UTF-8, without failing the query.
- Exception: MySQL rounds FLOAT in text (16777217 becomes 16777200). Pure SELECTs with a FLOAT column go through the binary
  protocol and are formatted here.
- In SQLite the type belongs to each value. NULL is tested first: `sqlx` returns the column's declared type and would read 0.
- Postgres types `sqlx` does not know have their names fetched through the helper connection.

**Consequence.** In queries with FLOAT, trailing zeros of the DATETIME/TIME fraction are omitted (the value is the same).

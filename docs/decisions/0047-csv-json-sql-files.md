# 0047: Export and import

**Decisions**
- Exporting writes to a temporary next to the destination and only swaps at the end; a failure or cancellation does not touch
  the previous file.
- CSV: NULL is an empty field and an empty string is `""`. On import, a quoted field is never NULL, as in `COPY`.
- JSON: BIGINT, DECIMAL, `NaN` and JSON with numbers of more than 15 digits come out as text.
- Importing uses batched INSERTs in a single transaction. If a batch fails, its rows are repeated one by one to report the
  line of the file.

**Consequence.** Importing is slower than `COPY`/`LOAD DATA`, but it is the same in the three databases and needs no privilege.

# 0063: SQL Server, Oracle, ClickHouse, MongoDB and Redis

**Context.** The databases module covered MySQL/MariaDB, PostgreSQL and SQLite. The five others have to work without installing
anything else, through an SSH tunnel, with cancellation, read-only connections and confirmation of destructive commands.

**Decision.** All of them go through the same session, `Driver` and `Conn` traits, in `crates/db/src/driver/`.

| Database | Client | Why |
|---|---|---|
| SQL Server | `tiberius` | Pure Rust TDS. Patched: see below |
| Oracle | `oracledb`, pinned to one beta | Oracle's own pure Rust driver. The stable alternatives need the Instant Client |
| ClickHouse | its HTTP interface, over `reqwest` | The port every server and proxy exposes, and the server converts the values to text |
| MongoDB | `mongodb`, with raw commands | Every type of the server, replica sets and `mongodb+srv` |
| Redis | written here, over RESP | The commands are typed by the user; a client library would only add its own typing |

MongoDB is queried with the syntax of its shell, read by a small parser: `db.collection.find({…})` and the usual methods. It is not
JavaScript: there are no variables or functions. Redis takes one command per line.

`src/lib/engines.ts` says what each one offers, so that the interface hides the rest; the core refuses it too:

| | Edit rows, import CSV | EXPLAIN | EXPLAIN ANALYZE | DDL | Dump |
|---|---|---|---|---|---|
| SQL Server, Oracle | yes | yes | no | yes | no |
| ClickHouse | no | yes | no | yes | no |
| MongoDB | no | no | no | yes | no |
| Redis | no | no | no | no | no |

ClickHouse has no transactions to undo an edit, and its updates are asynchronous.

**`tiberius` is patched**, in `vendor/tiberius`. Cancelling a query left the connection one answer behind, and the only way out
was to discard it, with the user's open transaction. The [README](../../vendor/tiberius/README.md) says when to delete the copy.

**`aws-lc` enters the build.** The Oracle client enables the default features of `rustls`, which compile it, and offers no
choice. `ring` stays as the provider of the process, set by `hostdeck_db::install_crypto()` at startup and by each driver that
builds its own TLS configuration. The rule in [development.md](../development.md) still applies to our own code.

**Consequences.**

- The build compiles `aws-lc-sys`, which needs a C compiler, and takes longer.
- The Oracle client is a beta: its version is exact, and each update needs the Oracle tests. It loses the key order of JSON
  columns, and time zones are shown in UTC.
- Oracle confirms each statement by itself, unless the script starts a transaction with `SET TRANSACTION` or `SAVEPOINT`.
- `tiberius` reads `money` as a floating-point number: cast it to `decimal` when the last digits of a large value matter.
- ClickHouse, MongoDB and Redis do not negotiate TLS: the port either speaks it or does not. "Prefer" is not offered, and an
  imported "prefer" connects without TLS.
- MongoDB and Oracle through an SSH tunnel cannot check the name in the certificate, because their clients check the address
  they connect to. The connection is refused instead of skipping the check.

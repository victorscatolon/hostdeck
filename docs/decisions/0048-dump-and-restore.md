# 0048: Dump and restore with the database's tools

**Decisions**
- With an SSH host, the tool runs on the server; without one, the tool installed on the computer is used.
- Secrets never go in arguments: on the server they arrive through standard input, into a 0600 option file in a temporary
  folder deleted by `trap` (MySQL) or into the process environment (Postgres). The same holds locally.
- Restoring in Postgres is all or nothing: `BEGIN` and `COMMIT` are sent by us, and a drop undoes it.
- In MySQL the DDL commits by itself, so cancelling leaves what already went in. A connection that drops in the middle of a
  statement does not run the piece received: the remote script appends invalid text at the end.
- SQLite: `VACUUM INTO` both ways. Restoring requires that nobody is using the file, so as not to inherit a `-wal`.

**Consequence.** A dump is code run by the client: only restore a file from a trusted source.

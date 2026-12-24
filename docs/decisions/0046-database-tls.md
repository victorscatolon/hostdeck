# 0046: Database TLS through a tunnel

**Context.** With a tunnel, the address is 127.0.0.1 and the certificate belongs to the real server.

**Decisions**
- The name verified is `server_name`; the connection still goes to the tunnel's address.
- `verifyCa` without a CA file is refused: it would accept any public certificate for any name.
- Dump and restore repeat the chosen mode in the tools. Where the MariaDB client does not separate CA from name, it verifies
  both.

**Consequence.** `sqlx` adds the public CAs to the given one; with `verifyCa` and a custom CA, a public certificate also
passes. Whoever needs a guarantee uses `verifyFull`.

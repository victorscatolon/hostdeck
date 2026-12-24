# 0022: One supervisor task per host

**Context.** Terminal, SFTP, tunnels and databases share the connection, which may drop and come back.

**Decision.** Each `host_id` has a task that opens, watches and reopens the session, with exponential backoff from 0.5 to
30 s and half of the interval random. `SshConnection` points to the host and not to the session, so each new channel goes
out on the current session. Only network errors are retried: an authentication or key failure ends it. The backoff only
resets if the session lasted 30 s.

**Consequences.**
- An open stream does not survive the drop: it ends with `ConnectionReset`, never with an EOF that looks like success.
- Jump hosts belong to the connection and are not shared with the pool.
- There is no idle closing: the connection lasts until `disconnect`.

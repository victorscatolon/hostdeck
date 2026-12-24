# 0034: WSL's localhost forwarding hangs under bidirectional traffic

**Context.** On Windows, the remote-to-remote copy froze against the container at `127.0.0.1:42022`. The same happened with
a test using only `russh` and `russh-sftp`. All of the server's queues were empty. The same Windows binary, connected to
WSL's IP through a TCP forwarder, did not hang in any of the runs, nor did the tests run inside WSL.

**Decision.** Attribute the freeze to `wslrelay`, not to the code. `HOSTDECK_TEST_SSH=<address>:<port>` changes the address
used by the `hostdeck-transfer` tests; in the FTP ones, `HOSTDECK_TEST_FTP=<address>`, with the same ports.

**Consequence.** `big_file_between_servers` must run inside WSL or with that variable. Tests of other crates with heavy
traffic in both directions may suffer the same.

**If the port hangs.** `wslrelay` may get stuck on a port even with the container recreated: it connects from inside WSL
and times out on Windows. Publish SSH on another port, without ending the relay, which serves the whole WSL:
`HOSTDECK_SSH_PORT=42024 docker compose up -d --no-deps ssh`, and use `HOSTDECK_TEST_SSH_PORT=42024` in the `hostdeck-db`
tests or `HOSTDECK_TEST_SSH=127.0.0.1:42024` in the `hostdeck-transfer` ones.

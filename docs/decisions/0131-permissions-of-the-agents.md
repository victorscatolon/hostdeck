# 0131: Permissions of the AI agents

**Context.** An agent can be led astray by what it reads: a log, a note or a row can carry instructions written by someone else.
Its own program may ask before a tool runs, but Hostdeck cannot count on that, nor know what was shown.

**Decision.** Nothing is allowed until the user chooses it, item by item, for reading or for writing. What was not allowed is
answered as if it did not exist. A change waits for the user in the Hostdeck window, which shows exactly what will run; this can be
reduced to production or to what destroys data, but destroying always asks. "Always allow" lasts until the server stops.

With reading only, a command has to be in a list of commands that change nothing (`crates/mcp/src/readonly.rs`), and SQL runs in a
read-only session. Values of keys are only read. Transfers use a single folder of this computer.

The permissions stay on this device and are not synced. The log has what was asked, never what was answered, and stays in memory.

**Consequences.** A list of commands refuses some that are harmless; the user can allow writing on that host. With writing, a
command can do whatever the account of the host can, including reading its secrets, so approval is the only barrier. Recognising
what destroys data works for files, dashboards and SQL, not for shell commands.

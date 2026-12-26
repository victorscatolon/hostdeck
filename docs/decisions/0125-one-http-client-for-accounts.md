# 0125: One HTTP client for the accounts of other tools

**Context.** Observability, Git and boards all send a token to a server the user configured, sometimes through an SSH host.
The client was inside `crates/observe`, and only read.

**Decision.** `crates/client` has it, and the three modules use it. A request goes only to the origin of the account and
redirects are not followed ([ADR 0100](0100-one-contract-for-every-source.md)). Logs and attachments are often kept in another
server, so `download` follows redirects: from the first one that leaves the origin, the request has no token and no header of
the account, and the address cannot drop from HTTPS to HTTP nor point to this computer. The client never repeats a request:
whoever writes checks the state first, because a request without an answer may have been applied.

A refusal (4xx) and an unreachable server have different error codes, so that a screen can say "offline" only when it is.

**Consequences.** `crates/http`, the engine of the API client, stays separate: it sends whatever the user writes, to any address.
Pages are followed only inside the origin, so a server behind a proxy that announces another address needs page numbers.

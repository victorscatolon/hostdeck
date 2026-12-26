# 0104: Observability tools for AI agents, without a server

**Context.** An MCP server is planned but does not exist yet. An agent investigating a problem benefits from the same sources as
the user, but whatever it reads goes to a model provider, and logs can carry text written by an attacker.

**Decision.** `crates/observe/src/agent.rs` has the tools, independent of any protocol: definitions, permissions, limits, masking
and the record of what was asked. A server only has to implement `AgentBackend` and pass the calls on. Everything is denied by
default, per source, and production needs a permission of its own. The tools only read. Common shapes of secrets are masked, and
every answer says that its content is not to be trusted.

**Consequences.** Nothing is reachable by an agent until the server and its permission screen exist. Masking is best effort: the
permission screen has to say that logs go to the provider of the model. Tools of the future server that change something need a
confirmation of their own, because the text these return may try to trigger them.

**Later.** The server exists since [0130](0130-mcp-server-in-the-app.md), and the permissions are in
[0131](0131-permissions-of-the-agents.md).

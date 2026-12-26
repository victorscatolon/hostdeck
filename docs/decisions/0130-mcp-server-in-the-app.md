# 0130: An MCP server inside the app

**Context.** AI agents are useful with the hosts, databases, notes and sources that are already in Hostdeck. Everything they need
is behind the vault, and the programs that run them connect in two ways: some start a local process and talk to it by standard
input and output, others open an HTTP address. Claude for the desktop only accepts the first for a server on the same computer.

**Decision.** The server runs in the app, in `crates/mcp`, and only listens on 127.0.0.1, with a token and a check of `Host` and
`Origin`. `hostdeck --mcp` is the process the programs start: it has no access of its own, and passes each call to the open app,
finding the port and a token of that run in `mcp.json`, in the data folder. The protocol is written by hand, for the versions with
and without a session, because the part used is small: tools, with one JSON answer each.

SSH connections are the ones of the app. The shell of each host and the database sessions belong to an agent and stay open between
calls, so that a folder, a variable or a cost of connecting is not lost.

**Consequences.** Agents only work with Hostdeck open and unlocked, which is also what lets the user see and stop them. The path
of the program is in the configuration of each agent, so moving Hostdeck means changing it there. ChatGPT in the browser needs the
tunnel of OpenAI, as it cannot reach this computer.

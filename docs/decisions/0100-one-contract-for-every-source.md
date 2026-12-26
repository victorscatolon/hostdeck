# 0100: One contract for every observability source

**Context.** Grafana, New Relic, SigNoz, the clouds and the hosts themselves answer in formats and languages of their own. The
interface, the command palette and the agent tools need to use any of them, and mix them on one screen.

**Decision.** Each tool is a module in `crates/observe/src/connectors` that implements `TelemetrySource`. Every answer becomes
one of a few shapes: series, table, logs, errors, traces or alerts. Simple filters (service, environment, text, only errors,
trace) mean the same everywhere and each connector translates them; anything beyond that is written in the tool's own language.
We did not invent a common query language: it would be worse than each original and always incomplete. `capabilities` says what a
kind supports, so that the interface hides the rest.

Requests leave from Rust and go only to the origin of the source. Redirects are not followed, because they could carry the token
to another server. Through an SSH host, HTTP is spoken over a channel of the connection, without opening a local port that other
programs could use; the certificate is still checked against the real name. The clouds use the login of their own CLI, so
Portopus keeps no cloud credential.

**Consequences.** A new source touches one module, the source form and the translations. What only one tool has does not appear,
except through its own language. Without following redirects, an address that redirects has to be corrected by the user. The
cloud sources need the CLI installed, which rules them out on mobile.

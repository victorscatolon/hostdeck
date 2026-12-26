# 0103: Queries shared in the core, refresh driven by the interface

**Context.** Several widgets, the palette and more than one pane may ask for the same thing. Some sources charge per query or
limit how many are made. The plan had a scheduler in Rust refreshing the open dashboards.

**Decision.** The interface decides when to refresh, because it is what knows whether the pane is visible, the window is hidden
and the vault is locked. `Engine`, in the core, takes care of cost: identical queries in progress are one request, an answer is
reused for five seconds, each source has at most four requests at a time, and a source that answers "too many requests" is left
alone for as long as it asks. Periods are rounded, so that widgets refreshing together ask for the same thing. If whoever started
a shared request gives up, the next one waiting takes over.

Automatic refresh never opens an SSH connection, which could ask for a password on its own. Only opening a dashboard or
refreshing by hand does. Queries on saved databases use a session of their own, always read-only, closed after five idle minutes.

**Consequences.** There is no refresh with the pane hidden, and so no alert from Portopus itself. The first query after a long
time may be slower. Answers stay only in memory and are forgotten when the vault locks.

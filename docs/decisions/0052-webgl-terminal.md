# 0052: WebGL lifecycle in the terminal

**Context.** The browser limits simultaneous WebGL contexts, and the driver may take them down.

**Decision.** Only visible terminals have a context. Hiding the tab releases it; a failure or loss of context switches to the
DOM renderer without losing the screen. The GPU preference takes effect immediately. `terminalAck` comes out of the
`term.write` callback, in batches of up to 128 KB or 40 ms: the core only sends more once the screen has caught up.

**Consequence.** Many open terminals do not exhaust the contexts. Going back to a tab recreates the context.

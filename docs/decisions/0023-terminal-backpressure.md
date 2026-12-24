# 0023: Terminal backpressure by acknowledged bytes

**Context.** The WebView draws more slowly than the network delivers.

**Decision.** The core counts the bytes delivered and not acknowledged. Above 512 KB it stops reading the channel, the
SSH window is not returned and the remote process blocks. Output goes out in batches of up to 64 KB with a minimum
interval of 4 ms, and the first byte after a pause goes out at once. Input runs separately, so Ctrl+C goes through with
the output stopped.

**Consequences.** Whoever does not call `ack` freezes the terminal. Beyond the limit, each terminal may hold up to two
channel windows (4 MB): one already read and another in transit.

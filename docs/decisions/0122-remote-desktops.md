# 0122: Remote desktops decoded in the core

**Context.** VNC and RDP should open in a pane, like a terminal, directly or through an SSH host. The interface runs in a WebView
that must not see passwords nor open connections, and that draws more slowly than a local network delivers.

**Decision.**
- **A record of its own.** `RemoteDesktop` follows `DbConnection`, with an optional SSH host. Making them protocols of a host
  would prevent a server from having SSH and a screen, and older versions would not be able to read that host after a sync.
- **Decoding in Rust.** Both protocols draw on the same `Screen` (`crates/desktop`), and the interface receives rectangles of
  pixels for a canvas. noVNC and IronRDP compiled to WebAssembly were ruled out: the password would go through the WebView,
  and WebAssembly would need a looser CSP.
- **The latest state, not a queue.** The interface acknowledges each frame it draws. With two pending, the core only marks what
  changed, and the next frame has the latest pixels. A slow or hidden pane therefore never shows old pictures nor uses more
  memory. It is the idea of [0023](0023-terminal-backpressure.md), with changes that can be merged.
- **Through SSH without a local port.** The stream is a channel of the SSH connection, so no other program of this computer can
  use it, unlike a tunnel.
- **Certificates like server keys.** They are kept under the address and, through a host, also under the host: every server has its
  own `127.0.0.1`.

- **Frames compressed with LZ4.** Crossing to the WebView is the slowest step, and it depends on the number of bytes: without
  compression, a whole 1920x1080 screen stayed at 27 frames per second. Large frames go as an LZ4 block, or as they are when
  they would hardly get smaller. The transparency byte, which has no use, never goes. The interface undoes LZ4 with a small
  function of its own.

**Consequences.** A picture that does not compress, such as a full-screen video, is limited by that crossing; see
[performance.md](../performance.md). The core keeps a copy of each open screen (8 MB for 1920x1080).

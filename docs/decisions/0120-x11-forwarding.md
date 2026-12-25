# 0120: X11 forwarding with a fake cookie

**Context.** Graphical programs of a host should open windows on this computer, as with `ssh -X`. Whoever reaches an X server
controls it: X11 does not isolate its clients.

**Decision.**
- An option of each host, off by default. The windows go to the X server already installed: `DISPLAY`, or `127.0.0.1:6000` on
  Windows, where VcXsrv and X410 listen. Bundling an X server was ruled out: it is large and each system already has a good one.
- Each terminal sends the server a random cookie. On every X11 channel, the core reads the setup message, compares the cookie in
  constant time and swaps it for the real one, read from the Xauthority file. A wrong cookie, or a session that did not ask for
  X11, never reaches the local display. The server never sees the real cookie.
- Only `MIT-MAGIC-COOKIE-1` is accepted, so the header of the message already says whether to go on, and the sizes the server
  sends do not decide how much is read.
- The access lasts as long as the terminal. Closing it also closes its windows; OpenSSH would keep them open. With connections
  shared by a pool, the server would otherwise keep the display after the user thinks everything is closed.
- If the server refuses X11, or this computer has no display, the terminal opens and a line in its output says so.

**Consequences.**
- **A hostile server can read the keys and the screen of the other X programs of this computer**, and send keys to them, while a
  terminal with X11 is open. The fake cookie does not prevent that. It is the access of `ssh -Y`: the restricted cookies of
  `ssh -X` depend on an extension that many servers lack and that breaks common programs. The option must warn about it.
- A real cookie is only sent to the display it belongs to. Without one, the connection goes on without authentication and the X
  server decides.
- `x11_status` makes a real connection, so a server that refuses this app counts as missing. The exception is XQuartz, which
  launchd starts on the first connection: there, only the existence of the socket is checked.
- There is a limit of 128 windows per SSH connection, because X servers stop at 256 clients.

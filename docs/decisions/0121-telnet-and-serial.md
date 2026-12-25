# 0121: Telnet and serial terminals

**Context.** Network equipment and boards are still managed over Telnet and serial ports. They need the same terminal as SSH:
tabs, backpressure and closing.

**Decision.**
- Both are new sources of `TerminalSession`, next to the SSH one, with the same flow control (ADR 0023).
- Telnet is a filter of our own, without input or output, over any stream. That is what lets it go through an SSH host. The
  protocol is small, and the known crates bring a client with its own connection.
- The filter only answers: it never starts a negotiation, because a plain TCP service would take it for text. It confirms only
  changes of state, so two sides cannot answer each other forever. It accepts ECHO, SGA, BINARY, TERMINAL-TYPE and NAWS and
  refuses the rest, including the options that would send environment variables.
- When the server does not echo, the terminal shows the typing and ends lines with CR LF. When it does, Enter is CR NUL.
- Serial uses `serial2-tokio`, behind the `local-terminal` feature, because phones have no such ports. `serialport` was ruled out
  because it is blocking and would need threads.
- The settings of a serial connection sync, but the name of the port stays on each computer.

**Consequences.**
- Telnet has no encryption: passwords cross the network in clear text. Through an SSH host, only the stretch after it is exposed.
- There is no local line editing. A service that reads lines receives a Backspace as it was typed.
- Neither reconnects by itself: the end of the connection ends the terminal.
- DTR and RTS are turned on when the port opens, as other terminals do, because many devices wait for them. Some boards, such as
  Arduino ones, restart with it.

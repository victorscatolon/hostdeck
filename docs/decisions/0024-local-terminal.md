# 0024: Local terminal with `portable-pty`

**Context.** The local terminal must have the same interface as the SSH one, and does not exist on mobile.

**Decision.** `portable-pty` 0.9 behind the `local-terminal` feature, on by default. The API is blocking: each terminal
uses three threads (reading, writing and waiting for the end).

**Consequences.**
- On Windows, ConPTY only starts after the emulator answers the cursor query (`ESC[6n`). xterm.js answers by itself, as
  long as the input is already wired when the output arrives.
- "Ignore Ctrl+C" is inherited on Windows. If the app is launched by a process in that state (some scripts and agents),
  local shells ignore Ctrl+C. Opened from Explorer, it works. Turning it back on requires `unsafe` FFI, forbidden in the
  workspace.
- Also on Windows, a command fired less than ~80 ms before closing the terminal survived in about 4% of the attempts (7
  in 160). Eliminating that requires a Job Object, also with `unsafe`. Ending the tree with `taskkill /T` was ruled out
  because it would close graphical programs opened from the terminal.

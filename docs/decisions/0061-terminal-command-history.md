# 0061: Terminal command history

**Context.** The terminal needs a history of the commands sent on each host. Recording keystrokes would store passwords typed at
prompts, and would miss completion, history recall and line editing. Shell integration scripts would have to be installed on
every server.

**Decision.** `src/lib/command-tracker.ts` reads the line from the screen: it marks where the cursor was when typing began and
reads from there when the first line feed after Enter arrives. What the shell does not echo, such as a password, is not on the
screen and cannot be read. Lines abandoned with Ctrl+C, input typed in full-screen programs and commands starting with a space
are left out. Commands are kept per host in the local database, encrypted, up to 5,000, and never sync. A preference turns the
history off.

**Consequences.** Commands typed before the prompt appears are not recorded, and neither are the lines of a multi-line paste
when the shell has no bracketed paste. A command that contains a secret in its text is recorded, as it would be by the shell.

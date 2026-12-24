# 0025: Initial folder and command of the remote terminal

**Context.** SSH has no way to ask for a shell in a folder.

**Decision.** With `cwd`, we open `exec /bin/sh -c 'cd <folder>; exec "$SHELL" -l'`, with the path in single quotes and
`./` before relative paths. The initial command is typed into the shell once open, to have aliases and show up in the
history.

**Consequences.** `cwd` requires `/bin/sh` on the server. If the folder does not exist, the error shows and the shell
opens in the home folder. The initial command runs again on every reconnection.

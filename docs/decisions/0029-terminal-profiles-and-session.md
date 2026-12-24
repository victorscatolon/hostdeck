# 0029: Terminal profiles, last session and global shortcut

**Context.** A computer has several shells, and each project its folder and variables. People also expect to find their
terminals again after closing the app.

**Decision.**
- The shells are detected when needed and never saved. A profile has a shell, a folder, a command to run on opening and
  variables. Profiles are part of the preferences, so they sync.
- A default shell that does not exist on this computer falls back to the first one. A profile whose shell is missing is an
  error, because its command was written for that shell.
- The open tabs are saved encrypted in the local database and never sync. Opening them again is off by default. It starts
  new shells in the same folders: neither the output nor the running programs come back. A host only connects when its tab is shown.
- The global shortcut shows or hides the window. It has no default, because it takes the keys from every other program.

**Consequences.** The variables of a profile are ordinary fields: encrypted on disk, but shown in the interface. They are not the
place for secrets.

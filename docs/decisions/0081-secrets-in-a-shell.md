# 0081: Secrets in a shell

**Context.** Pasting a token into a terminal, or using it in a snippet, takes it out of the vault. What the shell echoes would
end up in the command history, which reads the screen (ADR 0061).

**Decision.**
- The core writes the value straight into the terminal session. It never sends Enter, and refuses several lines when the
  program has no bracketed paste, because each line would run.
- A snippet variable points to a credential by id, not by name. The core fills it in, quoted for the place where it lands:
  outside quotes, or inside single or double ones. Local terminals on Windows use the rules of PowerShell, and the rest POSIX.
- The line that got a secret is left out of the history. The core also refuses to record a command that contains a saved secret,
  which covers recalling it with the arrow keys and pasting by hand. Values shorter than 8 characters, or with only lower-case
  letters, are not looked for: they would hide ordinary commands.
- The output of a snippet run on several hosts has the values replaced by `***`.

**Consequences.** The value still shows on the screen if the shell echoes it, and may stay in the shell's own history. While the
command runs, it is in the process list of the server. An environment variable would avoid that, but servers refuse unknown
ones by default. Here-documents and a `$(...)` inside quotes are not understood by the quoting. Remote Windows servers get POSIX
quoting, which `cmd` does not understand.

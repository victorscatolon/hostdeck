# 0028: Input editor of the terminal

**Context.** Editing a long command in the shell's own line is uncomfortable: no mouse, and line breaks depend on the shell.

**Decision.** An optional CodeMirror editor below the terminal, off by default. It needs the marks of
[ADR 0027](0027-command-blocks.md) to know when the shell waits for a command, so it only exists for local PowerShell, bash and
zsh. The shell receives the finished command, as a marked paste when it supports that.

- When a program takes over, the keys go to it at once and the editor leaves after 700 ms. Leaving for every quick command would
  change the height of the terminal, and the shell would draw everything again.
- Suggestions come from the encrypted command history. Tab completes files, folders, branches and program names, asked to the
  core, and the subcommands of a few common tools, listed in `src/lib/shell-input.ts`.
- The core reads folders by itself instead of asking the shell. It refuses network paths: just looking at one makes Windows send
  the user's credentials to that server. The branch is read from `.git`, without running git.

**Consequences.** Completions defined in the shell do not show up, nor do its aliases and functions. WSL has no completion of
program names. Without the editor, the shell keeps its own line, with everything the user configured.

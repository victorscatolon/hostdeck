# 0027: Command blocks in the terminal

**Context.** The terminal should know where each command starts and ends, to separate the outputs, show how each one ended and
copy or filter it. The shell has to tell, and users should not have to edit their configuration files for that.

**Decision.** The app starts the shell with a script of its own, in `crates/ssh/src/shells`, which loads the user's
configuration and then marks prompt, command, exit code and folder. The scripts are written to the data folder; `$PROFILE`,
`.bashrc` and `.zshrc` are not touched. There are scripts for PowerShell, bash and zsh, also inside WSL. cmd only tells its folder.

- The marks are `OSC 633`, with a random value for each terminal. The script removes that value from the environment before the
  first command, so a file printed on the screen cannot forge a command or a folder.
- The number matters: the console host of Windows delivers sequences it does not know ahead of the text around them. It keeps
  `OSC 133` and `OSC 633` in place.
- Other shells, and those on SSH hosts, are read through the common `OSC 133` and `OSC 7` when they already send them. Anyone can
  write those, so "run again" only types the command, and their folder is not used for branches or files.
- There is still a single xterm.js per pane. Blocks are markers in its buffer, drawn over it, so search, selection and
  full-screen programs work as before.

**Consequences.**
- A block disappears when its output leaves the scrollback or the screen is cleared.
- A prompt framework that replaces the prompt after the first command may hide the marks. The terminal still works, without
  blocks. The preference turns the scripts off.
- The bash 3.2 of macOS has no `PS0`, so the script uses a `DEBUG` trap there, unless the user already has one. A command that is
  only a subshell, such as `(make)`, gets no block in it.
- A Windows version whose console host does not know `OSC 633` may place the marks a few lines away.
- The end of a long command is shown inside the app, and the window asks for attention in the taskbar. There are no system
  notifications.

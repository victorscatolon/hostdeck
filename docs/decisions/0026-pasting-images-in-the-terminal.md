# 0026: Images and files pasted in the terminal

**Context.** A program in a terminal only receives text, so an image in the clipboard never reached the coding agents. Some of
them read the clipboard on their own, with a different key on each system, and none can do it from a remote host.

**Decision.** A pasted image is saved as a PNG and its path is pasted, quoted only when a shell needs it. Claude Code turns the
path into an attached image. Dropped files and files copied in the file manager follow the same way. On an SSH terminal the
files first go over SFTP to `~/.cache/portopus/inbox`, up to 100 MB each, and the path is the one on the host.

On Windows, Ctrl+V pastes, as in Windows Terminal; elsewhere it still belongs to the program. When the program turned on
bracketed paste, several lines go without confirmation, because nothing runs until Enter, and Shift+Enter sends a line break
(Ctrl+J).

**Consequences.**
- The images are **not encrypted**: the agent has to read them. They stay in `pasted`, in the data folder, and are deleted when
  the app starts, after 7 days. On the host, folder and files are private to the user, and the old ones are deleted the next
  time something is sent.
- Files copied in the file manager come before text, and text before an image: spreadsheets also offer a picture of the cells.
- vim on Windows loses Ctrl+V for the visual block; Ctrl+Q does the same.
- A server whose SFTP is confined to another root gives a path that its shell does not find.

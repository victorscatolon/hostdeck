# 0058: Restarting after an update on macOS

**Context.** Tauri's restart opens the new version with `open -n` while the old process is still running. The Dock then treats them
as two applications: the pinned icon belongs to the old one, and the new one gets another.

**Decision.** On macOS a small shell waits for this process to end and only then runs `open` on the bundle
(`src-tauri/src/relaunch.rs`). The other systems keep Tauri's restart. The process plugin was removed, because the interface now
asks through a command of the app (`update_restart`).

**Consequences.** The app takes a moment longer to come back. The update to the first version with this still uses the old restart.
The cause was found by reading the code of Tauri and still has to be confirmed on a Mac.

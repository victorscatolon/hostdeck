# 0035: Editing in an external program

**Decision.**
- Each session uses a private folder, with one subfolder per file to keep the original name. It watches the subfolder, not
  the file, because editors save by renaming.
- After 400 ms of silence, compares the hash with the last one uploaded. Events without a real change do not cause an
  upload.
- The upload requires the server to still have the downloaded version. If not, it reports `remoteChanged` and waits for
  `upload(file, true)`.
- A lock file tells live sessions from the leftovers of crashes. An edit that was saved and not uploaded is never deleted,
  neither on closing nor in the cleanup of the next start.

# 0015: Objects in a single folder

**Context.** Subfolders have different cost and semantics in SFTP, WebDAV and Google Drive.

**Decision.** Flat names; the "device prefix" is the beginning of the name. Every synchronization starts by listing the
folder once.

**Consequence.** Minimal providers (create, read, list, delete). Compaction keeps the list small.

# 0033: Hostile names and folder synchronization

**Decision.**
- Listing items with `/`, NUL, `.` or `..` are discarded. On Windows, invalid characters, device names and a trailing dot
  or space become `%XX`; names that differ only in case get a number.
- Destinations with `..`, an NTFS alternate stream or a relative path are refused.
- The comparison fails if any folder cannot be read: treating it as empty would lead to deletions.
- In `Mirror`, any difference copies the source. `Conflict` for the same time and different sizes only exists in `Both`.
- The preview lists every item to delete. Before deleting, it checks that the source still lacks it and that the
  destination is the same as in the preview. Folders only go if empty, so whatever appeared later is kept.

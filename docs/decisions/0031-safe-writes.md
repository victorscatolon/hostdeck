# 0031: Writing to a partial, atomic swap and resume

**Context.** A drop in the middle of an upload must not destroy the original, and the upload has to continue later.

**Decision.**
- Writes to `.hostdeck-<hash>.part` in the same directory. The hash covers source, destination, and the source's size and
  date: if it changes, the old partial is not recognised.
- Requests go in parallel, with an 8 MiB window per task and acknowledgement in order. A resume goes back one window, the
  most that may have been left with holes.
- Replaces with `posix-rename@openssh.com`. Without the extension, renames the original to `.bak`, puts the new one in
  place and only then deletes the old one, restoring it if anything fails.
- A destination that did not exist uses a rename without replacement: a file created in the meantime becomes a conflict.
- Writes directly only when creating the partial gives *permission denied*. Other errors, such as a full disk, fail
  without touching the original.

**Consequence.** With a direct write, a drop leaves the destination incomplete until the resume. An app that was killed
leaves partials behind, which the `Resume` policy reuses.

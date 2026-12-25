# 0094: Collections in a folder

**Context.** Teams keep collections in git, next to the code. The format of Postman v3 has one file per request, made for this.

**Decision.** A collection can be linked to a folder with Postman v3 files, which becomes its only source: it does not go through
the sync. Only the file that changed is written, through a partial file, and an edit touches only its own field, so that git
shows small differences. What the reader does not understand stays as it was.

- Secrets never go to a file. A variable is written as secret without a value and an authentication parameter becomes a
  reference; the values stay in the vault of each computer.
- The folder is untrusted input. Paths, symbolic links and junctions cannot lead out of it. The settings of the collection,
  its host, proxy and certificates come from this computer and not from the files.
- A request only sends a local file that the user chose here in a dialog, because a `git pull` could change the path. A path
  never takes variables, in any collection, because a script could change them.
- The folder is looked at every 2 seconds. `notify` was refused: its licence is not on the allowed list, and it does not see
  network drives nor WSL.
- Files have no ids, so an item moved outside keeps its own only when exactly one other matches it.

**Consequences.** Opening the same file in Postman works, except for what its format does not hold: the settings of folders and
timeouts, and the body modes that are not in use. Environments and the text of the specification stay in the vault. If someone
else changes a file during an edit, the user chooses between the two versions.

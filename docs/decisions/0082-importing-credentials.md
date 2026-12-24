# 0082: Importing credentials

**Context.** People already keep secrets in `.env` files and in password managers. Bitwarden documents its export in code, and
1Password in a page that leaves some codes out.

**Decision.** `hostdeck-import` reads `.env`, Bitwarden's JSON (plain or protected by a password) and 1Password's `.1pux`. Folders
and vaults become projects. Hidden fields and the notes of an item become extra secret fields, because recovery codes are often
kept there; other fields go to the notes. The preview shows no value. A protected export is authenticated before it is
decrypted, and its key derivation parameters are limited to the ones Bitwarden itself allows. The `.1pux` is read in memory, only
its data and up to 64 MiB.

**Consequences.** Attachments, passkeys and password history are not imported, and the preview says so. An export restricted to
the Bitwarden account cannot be opened outside it. An export in plain text stays on the disk: the app asks the user to delete it
and does not do it by itself. The codes missing from 1Password's page came from Bitwarden's importer and were not checked against
a real file.

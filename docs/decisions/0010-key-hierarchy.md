# 0010: Vault key hierarchy

**Context.** Changing the password must not require re-encrypting everything, and the sync has to publish something the
master password opens on another device without asking for the password again during setup.

**Decision.** The password derives (Argon2id, 64 MiB, 3 passes, 4 lanes) a key that only encrypts two others: the data
key and a random auxiliary key. The data key is also encrypted by the recovery kit and, if enabled, by a key kept in the
system keychain. The auxiliary key is the one that goes, encrypted, to the sync storage. Every password change generates
a new auxiliary key.

**Consequence.** The header can sit in plaintext in the database. The data key never leaves the device. Using the kit
replaces the password and the kit itself. Whoever copied an old header and knows the old password can still open the data
key, which does not change with the password.

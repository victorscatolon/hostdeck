# Synchronization protocol (format 1)

Implemented in `crates/sync` (engine and providers), `crates/store` (merge, outbox, cursors) and `crates/vault` (encryption).
The provider is just a store of objects: it runs no logic and needs no lock.

The app syncs when it starts, when the vault is unlocked, 4 seconds after the last local change, at the interval in the
preferences (5 minutes by default, 0 turns it off) and on request. It needs the vault unlocked. Transient failures are retried
with increasing delay.

## Objects

Everything lives in a single folder, without subfolders. The names only have random identifiers (16 hexadecimal digits) and
counters.

| Name | Content |
|---|---|
| `meta-<generation>-<id>` | Repository metadata (plaintext JSON). The greatest intact name applies |
| `<epoch>-<stream>-l-<seq>` | Log item: a batch of changes |
| `<epoch>-<stream>-s-<seq>-<id>-<part>-<total>` | Snapshot of the stream's own log up to `seq` |
| `<epoch>-<stream>-i-<n>` | Name, platform, id and last activity of the device |
| `<epoch>-<stream>-r-<target stream>` | Mark: the target stream was removed |

- **Epoch**: changes with the sync key and when switching providers.
- **Stream**: a prefix only one device writes to. It is new every time a device joins the repository. The only exception to
  the rule is deleting the stream of a removed device.

### Binary format

`"HDK" | version | minimum reader | nonce (24) | ciphertext and tag`

The content is compressed JSON (zlib) encrypted with XChaCha20-Poly1305 with the sync key. The header and the **object name**
are authenticated data: one object cannot be swapped for another.

### Metadata and key

The sync key is random. In the metadata it appears encrypted with an auxiliary key, which in turn is encrypted with the key
derived from the master password (Argon2id; parameters and salt in the object itself). The data key of the local vault is
never published. There is also a proof encrypted with the sync key, so that whoever is already in can detect forged metadata.

When the master password changes, the next sync publishes new metadata and deletes the previous one. To join from another
device, the password that counts is that of the last device that published it.

## Changes and merge

Each change carries `kind`, `id`, the changed fields (`value`, HLC instant and the author's version vector) and, when it
applies, a tombstone.

- For each top-level field, the greatest HLC `(ms, counter, device)` wins.
- The record exists if any field is newer than the tombstone. In that case it returns whole, because the old fields are still
  kept (encrypted) under the tombstone. Secrets are an exception: the value is deleted.
- The merge is idempotent, commutative and associative.
- The **version vector** says what the author had already seen. If the winner did not know the loser and the values differ,
  the losing version becomes a local, restorable conflict. The vector does not influence who wins.
- A wrong clock does not prevent convergence. A device running ahead wins concurrent edits until the others sync with it; from
  then on, their clocks start from that instant.

## One synchronization

1. Lists the objects and checks the metadata. A different epoch, a moved repository or the removal of this device stop here,
   without writing anything.
2. If someone wrote to our own stream (a database copied to another machine), takes on a new identity and stream.
3. Publishes a changed password and the device data (at most once an hour).
4. **Receives** each stream: the snapshot, only if the log does not reach the cursor, and the log up to the first gap. The
   data and the cursor are written in the same transaction.
5. **Sends** the outbox in batches. Each batch is encrypted and saved in the database before being sent, and a retry sends the
   same bytes. If there is already something under the name: identical counts as sent, truncated is rewritten, and other valid
   content indicates a duplicated identity.
6. Finishes pending removals, deletes old epochs and, with 64 items in the log, compacts.

Every step can be interrupted and repeated. A damaged object only blocks its own stream; the rest syncs and the `Corrupted`
error shows up at the end.

## Compaction

The owner combines what **it** published into a snapshot and only then deletes the corresponding log. It does not depend on
the state of the others: whoever was offline reads the snapshot instead of the items it missed, and reapplying it is
harmless. If objects vanish in the middle of a read, the reader redoes the listing. An incomplete or damaged snapshot is
ignored.

## Joining, migrating, removing and rotating the key

- **Joining or setting up**: resets cursors and outbox and enqueues all the syncable state. Resending is harmless and
  guarantees that nothing pending is lost in any of the cases below.
- **Migrating**: syncs with the current provider, creates the repository at the new one and marks the old one as moved. The
  old objects stay there, encrypted; deleting them is the user's decision. The other devices receive `syncMoved` and have to
  join at the new address.
- **Removing a device**: writes the mark, republishes in its own stream what the removed one had published and deletes its
  objects. The removed one receives `syncDeviceRemoved`. It keeps what it already downloaded **and the key**.
- **Rotating the key**: saves the new key in the database, publishes the metadata of the new epoch, resends the state and
  deletes the old epoch. The others receive `syncKeyRotated` and join again with the password.

## Versions

- `minimum reader` only goes up when the semantics change. A client below it stops with `NewerFormat`, without moving cursors
  or writing.
- Unknown fields and record types are stored, resent and compacted without loss, including inside nested objects.
- Unknown object types are ignored and never deleted.

## Secrets

Off by default; the option belongs to each device and controls what it **sends**. When turned on, the existing secrets are
enqueued. Received secrets are always applied. A record that refers to a secret, such as a credential, syncs without it. Turning it off does not delete those already sent: for that, turn it off
everywhere and rotate the key.

`workspace`, `knownHost` and `syncConfig` are never sent, and are refused if they arrive. Query history is not a record and
never syncs.

## What the provider can see

Number and size of the objects, times, number of devices and epoch changes. The metadata lets it, or whoever reads the
storage, try to guess the master password offline; the cost of each attempt is that of Argon2id. It can also
delete or hide objects: a gap in the log holds that stream back, but the omission of the most recent items is not detectable.

## Backup file

The manual backup uses the same encryption but is not part of the protocol:

`"HDBK" | version | envelope size (u32, little-endian) | JSON envelope | nonce, ciphertext and tag`

The envelope has a random key encrypted with the backup's own password (Argon2id). The content is compressed JSON with all the
records, **including secrets**, workspaces and accepted server keys, but not the query history or the sync configuration. On
import, the content of the file prevails, except over server keys already accepted, and what is not in it is kept.

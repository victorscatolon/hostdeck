# 0071: Attachments outside the records

**Context.** Compaction downloads everything the device published, merges it in memory and sends it again (ADR 0013). The backup
is a single JSON in memory. Images and PDFs inside records would make both unusable.

**Decision.** The record of an attachment has only its metadata and a content id. The content is stored in encrypted chunks in
its own table. In the sync it becomes a new type of object in the stream of the device that sent it, written once and never
compacted. Files above a size limit stay local, with a warning. The backup gets a second format, written in parts.

**Consequences.** Older versions already ignore object names they do not know and never delete them, so the sync format does
not change. In return, new code has to handle these objects where the log is handled today: removing a device must copy the
ones nobody else has, and rotating the key must send them again. An attachment is only deleted from the storage after a
grace period, because another device may still refer to it. The app keeps reading backups in the first format.

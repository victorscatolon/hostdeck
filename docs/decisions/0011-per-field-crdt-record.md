# 0011: Record as a per-field CRDT, with a version vector

**Context.** The merge must not depend on delivery order, and only truly concurrent edits should produce a conflict.
`core::sync::Op` carries no causal information and uses a closed enum for the type.

**Decision.** `store::Change` replaces `Op` in the database and the sync: each field has a value, an HLC and the author's
version vector, and the type is text. The vector only classifies conflicts. Deleting keeps the fields under the
tombstone, except in secrets.

**Consequence.** A concurrent edit newer than the deletion brings the record back complete, not a host without an
address. The deleted content stays encrypted in the database and the storage. Types and fields from future versions pass
through old versions. The conflict list is local to each device.

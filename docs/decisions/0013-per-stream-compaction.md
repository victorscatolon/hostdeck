# 0013: Each device compacts only its own log

**Context.** A global snapshot would require coordination and knowing how far each device has read.

**Decision.** The snapshot summarises only what its owner published and is built from the storage, not from the local
database. The log is only deleted after the complete snapshot. Removing a device republishes its content before deleting.

**Consequence.** No locks and no deadline for whoever is offline. Local secrets that were not sent do not leak into the
snapshot. The volume grows with devices × records, acceptable for this kind of data.

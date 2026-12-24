# 0012: Outbox only with sync on

**Context.** Recording pending changes with no destination would make the outbox grow forever.

**Decision.** The outbox only receives changes while a repository is attached, in the same transaction as the edit. On
attaching (setting up, joining, migrating or rotating the key), all the syncable state is enqueued.

**Consequence.** A single mechanism covers the first load, the migration and the return of a device. The cost is
resending everything at those moments, which is rare and harmless.

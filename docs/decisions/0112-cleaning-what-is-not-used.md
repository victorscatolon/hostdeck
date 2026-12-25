# 0112: Cleaning what is not used, item by item

**Context.** The `prune` of the engine deletes whatever is unused at the moment it runs, which may not be what the user has just
seen. A deleted volume does not come back.

**Decision.** "Clean unused" lists what nothing uses, stopped containers included, and removes only the chosen items, one by one
and without force. Volumes start unchecked. Removing a container never removes its volumes.

**Consequences.** Slower than `prune` with hundreds of items. Something that came into use in the meantime is refused by the
engine and shown as a failure. The build cache is not cleaned.

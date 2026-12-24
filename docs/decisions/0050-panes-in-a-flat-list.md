# 0050: Panes in a flat list

**Context.** Drawing the split tree with recursive components remounts the panes when the tree changes, and a remounted
terminal loses its session.

**Decision.** The tree (`src/lib/layout.ts`) only describes geometry. The panes are a flat list, absolutely positioned and
keyed by id. Hidden tabs stay mounted with `v-show` and only mount on the first visit. Locking the vault hides the shell and
makes it inert, without taking sessions down.

**Consequence.** Splitting, closing and resizing never restart a live pane. An open tab takes memory until it is closed.

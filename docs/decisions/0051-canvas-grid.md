# 0051: Our own canvas grid

**Context.** Results with 100 thousand rows have to scroll at 60 fps, with exact values.

**Decision.** A canvas the size of the visible area draws only the cells in view, on demand, without an animation loop.
Above 12 million pixels of height the scroll is scaled, because browsers limit the height of an element. A `role=grid`
mirror with the visible window serves screen readers.

Values are always text. Sorting compares sign, magnitude and digits (`src/lib/decimal.ts`), without `Number`. Sorting and
filter apply to the rows already loaded; the screen says when there are more on the server.

**Consequence.** Measured with `pnpm measure`: 1 to 3 ms of main thread per frame with 100 thousand rows. Selection, copying
and editing are our own code, covered by tests.

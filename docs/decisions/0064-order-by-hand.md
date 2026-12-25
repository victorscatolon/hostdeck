# 0064: Order by hand in the sidebar

**Context.** Items were always listed by name. Whoever has many connections wants the ones used most at the top.

**Decision.** Each record has a `sort` number. Zero means it was never placed: those come after the placed ones, by name, so nothing
changes for whoever does not drag. A move writes only the records it needs, between the numbers of its neighbours. Numbers inside
the records were chosen over one list of ids because two computers can then move different items without a conflict. The place never
counts as a sync conflict: the latest one stays.

**Consequences.** The order is the same on every computer. The first move in a list by name also numbers the items above it. An
older version lists by name and keeps the number.

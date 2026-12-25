# 0062: Groups for databases

**Context.** Only hosts had groups. Databases without a host, or many of them, could only be told apart by tags.

**Decision.** `Group` has a `scope`, host or database, and `DbConnection` has a `groupId`. The two trees never mix: a group has
the scope of its parent, and each form lists only its own. Groups saved before this are host groups, by default. The folders of
an imported DBeaver workspace become database groups. This replaces the use of tags described in
[0060](0060-importing-from-other-programs.md).

**Consequences.** The same folder for hosts and databases has to be created twice. A database linked to a host appears in the
deck by itself only when it is in a group; otherwise it stays on the host's card.

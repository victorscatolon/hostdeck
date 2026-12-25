# 0101: A record for each widget

**Context.** Dashboards sync between devices, and the merge works per top-level field ([sync protocol](../sync-protocol.md)).
With the widgets in a list inside the dashboard, changing two different widgets on two devices would be a conflict.

**Decision.** `Dashboard` and `Widget` are separate records, and the widget points to its dashboard. Deleting a dashboard deletes
its widgets in the same transaction. A widget whose dashboard was deleted on another device is not shown. Positions that overlap
after a merge are rearranged when drawn, without saving.

A widget says where its data comes from with a `SourceRef`: a saved source, a host or a database. Favourite applications and the
host they run on are `ServiceLink` records, because they belong neither to the source nor to the host.

An exported dashboard is a JSON file with a version. It has the name of each source, to help choosing another, and no token,
address, host or id. After importing, no widget has a source, and those with a query of their own show it and only run once the
user agrees: the file may come from anyone, and the query would run with the user's permissions.

**Consequences.** Two devices can edit different widgets and both edits survive. Moving many widgets writes many records. The
queries in an exported file may contain internal names, and the interface says so.

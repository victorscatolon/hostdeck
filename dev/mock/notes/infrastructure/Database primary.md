---
tags: [server, database/postgres]
aliases: [db-primary, Postgres]
status: active
environment: production
cores: 16
monitored: true
since: 2023-08-01
---
# Database primary

PostgreSQL 17 on [db-primary](hostdeck://host/h-db1). The shop connects with the user `app`, and the connection is saved as
[shop (primary)](hostdeck://database/d-shop).

> [!danger]- Things that already went wrong
> - An `UPDATE` without `WHERE` on 2025-02-14.
> - A full disk caused by old WAL files. See [[Restore a backup]].

## Useful queries

```sql
SELECT pid, state, now() - query_start AS running, query
FROM pg_stat_activity
WHERE state <> 'idle'
ORDER BY running DESC
LIMIT 20;
```

```sql
SELECT relname, pg_size_pretty(pg_total_relation_size(oid)) AS size
FROM pg_class
WHERE relkind = 'r'
ORDER BY pg_total_relation_size(oid) DESC
LIMIT 10;
```

## Replication

```mermaid
flowchart LR
  app[Shop] --> primary[(db-primary)]
  primary -- WAL --> standby[(db-standby)]
  primary --> backup[/Nightly backup/]
```

The lag must stay below ==10 seconds==. Above that, open [[Failover]].

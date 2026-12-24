---
tags: [runbook, database/postgres]
aliases: [Backup restore]
area: database
severity: 1
minutes: 90
reviewed: 2026-11-10
automated: false
owner: "[[Carlos Menezes]]"
cover: "[[rack.png]]"
---
# Restore a backup

Restore to [shop-staging](hostdeck://host/h-hml) first, never over the [[Database primary]].

## Before

- [x] The backup of the night exists
- [ ] There is space for twice its size
- [ ] [[Carlos Menezes]] knows about it

## Commands

```bash
pg_restore --list shop.dump | head
createdb shop_restored
pg_restore --jobs=8 --dbname=shop_restored shop.dump
```

```sql
-- The newest order must be from last night.
SELECT max(created_at) FROM orders;
```

> [!example]+ How long it takes
> For $s$ gigabytes and $j$ jobs, about $t = \frac{4s}{j}$ minutes.
>
> > [!note] Nested
> > With 180 GB and 8 jobs, 90 minutes.

The plan is part of [[Backup overhaul]].

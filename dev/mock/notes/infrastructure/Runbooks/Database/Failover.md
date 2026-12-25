---
tags: [runbook, database/postgres, oncall]
area: database
severity: 1
minutes: 15
reviewed: 2026-08-21
automated: false
owner: "[[Carlos Menezes]]"
---
# Failover

## Before you start

Be sure that the [[Database primary]] is really down, and not only the network. ^be-sure

## Sequence

```mermaid
sequenceDiagram
  participant O as On-call
  participant S as Standby
  participant W as Web servers
  O->>S: pg_ctl promote
  S-->>O: ready
  O->>W: change the address
  W-->>O: selling again
```

## After

- [ ] Write the times in the daily note
- [ ] Rebuild the old primary with [[Restore a backup|a backup]]
- [ ] Tell [[Ana Lima]] and [[Fernanda Rocha]]

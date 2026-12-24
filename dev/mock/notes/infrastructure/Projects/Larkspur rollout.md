---
tags: [project, web]
status: in progress
priority: 1
start: 2026-10-05
due: 2026-12-18T18:00
budget: 12500.5
done: false
team: ["[[Ana Lima]]", "[[Fernanda Rocha]]"]
---
# Larkspur rollout

New checkout of the shop, turned on for one group of customers at a time.

```mermaid
gantt
  dateFormat YYYY-MM-DD
  section Rollout
  5 percent   :done, a, 2026-10-05, 14d
  50 percent  :active, b, after a, 30d
  Everyone    :c, after b, 14d
```

## Tasks

- [x] Feature flag on [[Web servers]]
- [x] Dashboard in [[Monitoring]]
- [ ] Load test with twice the traffic #todo
  - [x] Script
  - [ ] Report
- [ ] Remove the old checkout

## Decisions

1. The flag is read from the database, see [[Database primary#Useful queries]].
2. Going back takes less than a minute: ![[Restart Nginx#Steps]]

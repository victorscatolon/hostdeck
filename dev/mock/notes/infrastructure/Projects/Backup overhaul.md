---
tags: [project, database]
status: planned
priority: 2
start: 2027-01-11
due: 2027-02-26
budget: 3000
done: false
team: ["[[Carlos Menezes]]"]
---
# Backup overhaul

Move the nightly backup to object storage and test the restore every week.

> [!abstract] Goal
> Lose at most **15 minutes** of orders, and be back in **one hour**.

- The procedure stays in [[Restore a backup]]
- The cost is $180\,\text{GB} \times 30$ days
- Contract with the provider: ![[storage-contract.pdf]]

Blocked by [[Capacity plan 2027]].

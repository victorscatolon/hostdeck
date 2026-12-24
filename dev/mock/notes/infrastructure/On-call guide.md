---
tags: [oncall, guide]
owner: "[[Ana Lima]]"
reviewed: 2026-11-02
---
# On-call guide

The shift goes from Monday 09:00 to Monday 09:00. Hand it over in the [[2026-11-16|daily note]] of the day.

## First five minutes

1. Look at [[Monitoring]] and find what is red.
2. Acknowledge the alert, so nobody else starts the same work.
3. Open the runbook of the service.
4. Write what you do in today's daily note.

> [!warning] Production
> Do not restart the database before reading [[Failover#Before you start]].

## Who to call

| Area       | First              | Second               |
| ---------- | ------------------ | -------------------- |
| Web        | [[Ana Lima]]       | [[Carlos Menezes]]   |
| Database   | [[Carlos Menezes]] | [[Fernanda Rocha\|Fernanda]] |
| Deliveries | [[Fernanda Rocha]] | [[Ana Lima]]         |

## Severity

| Level | Means                   | Answer in |
| :---- | :---------------------- | --------: |
| 1     | The shop does not sell  |     5 min |
| 2     | Something is slow       |    30 min |
| 3     | Nobody noticed it yet   |     1 day |

We page again after 15 minutes without an answer. ^escalation

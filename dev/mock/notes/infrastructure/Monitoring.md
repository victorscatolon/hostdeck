---
tags: [server, monitoring]
status: active
environment: internal
cores: 4
monitored: false
since: 2025-01-20
---
# Monitoring

Grafana and Prometheus run on [monitoring](hostdeck://host/h-mon). The tunnel is called *Grafana* in Hostdeck.

## Dashboards

- **Shop**: orders per minute, errors, response time
- **Machines**: CPU, memory and disk of [[Web servers]] and the database primary
- **Certificates**: days left, used by [[Rotate certificates]]

## Alerts

An alert needs a runbook. The delay follows ![[On-call guide#^escalation]]

- [x] Disk above 80%
- [x] Replication lag
- [ ] Certificate expiring #todo
- [ ] Queue growing for 10 minutes #todo

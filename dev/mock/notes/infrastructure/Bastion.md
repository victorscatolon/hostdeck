---
tags: [server, access]
status: active
environment: internal
cores: 2
monitored: true
since: 2022-05-30
---
# Bastion

The only machine reachable from outside: [bastion](portopus://host/h-bastion). Everything else goes through it as a jump host.

- Keys only, no passwords[^1]
- One key per person, removed on the day the person leaves

[^1]: Except the emergency account, kept in the safe. See [[On-call guide]].

---
tags: [runbook, web/nginx]
area: web
severity: 2
minutes: 5
reviewed: 2026-10-12
automated: true
owner: "[[Ana Lima]]"
cover: "[[web-traffic.svg]]"
---
# Restart Nginx

For [[Web servers]]. Try a reload first: it does not drop connections.

## Steps

- [ ] Check the configuration
- [ ] Reload on `web-02`
- [ ] Look at the error rate in [[Monitoring]] for two minutes
- [ ] Reload on `web-01`

```bash
set -euo pipefail
sudo nginx -t
sudo systemctl reload nginx
systemctl status nginx --no-pager
```

> [!question] Why web-02 first?
> It receives less traffic. ==Never both at the same time.==

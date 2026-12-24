---
tags: [runbook, web/nginx, security]
area: web
severity: 3
minutes: 20
reviewed: 2026-09-01
automated: false
owner: "[[Fernanda Rocha]]"
cover: "[[certificate.png]]"
---
# Rotate certificates

The certificate renews by itself. This is for when it does not.

1. Enter through the [[Bastion]].
2. Run `sudo certbot renew --dry-run`.
3. If it passes, run it without `--dry-run`.
4. Then do [[Restart Nginx#Steps]].

![[certificate.png]]

~~The old wildcard certificate~~ is no longer used.

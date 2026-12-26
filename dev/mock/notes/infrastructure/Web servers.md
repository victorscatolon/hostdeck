---
tags: [server, web/nginx]
status: active
environment: production
cores: 8
monitored: true
since: 2024-03-11
related: ["[[Restart Nginx]]", "[[Rotate certificates]]"]
---
# Web servers

Two equal machines behind the load balancer: [web-01](portopus://host/h-web1) and [web-02](portopus://host/h-web2).
Nginx and PHP run directly on them, without containers.

![[web-traffic.svg|480]]

## Layout

- `/var/www/shop/current` points to the active release.
- `/var/www/shop/releases` keeps the last five.

```bash
# Which release is live?
readlink -f /var/www/shop/current
sudo nginx -t && sudo systemctl reload nginx
```

## Limits

Each worker takes about 60 MB, so the pool fits

$$
n = \left\lfloor \frac{M_{total} - M_{system}}{60} \right\rfloor
$$

which gives $n = 120$ on these machines. ^pool-size

%% The number of 2025 was 80. Remove this after the next review. %%

See also [[Monitoring#Dashboards]] and [[Bastion]].

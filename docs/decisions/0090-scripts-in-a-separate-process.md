# 0090: Scripts in a separate process, with QuickJS

**Context.** Postman collections carry JavaScript, and many of them are from someone else. The CSP forbids `eval` in the
WebView, and a script there would be next to an interface that can ask for secrets. Postman's own sandbox needs Node or a
browser.

**Decision.** QuickJS-NG through `rquickjs`, with our own `pm` object. The app starts its own executable again with
`--script-host`; that process only runs scripts and talks through standard input and output. It gets no file, network or
process access: requests, cookies and secrets are asked of the core, and a secret is delivered only when the script reads it.
Time, memory, output, timers and requests have limits. The environment is not inherited, apart from the time zone, the
language and what the system needs to load the program.

The user allows the scripts of an imported collection once. The permission is local and holds a hash of the scripts, so a
change that comes from outside the app asks again. `boa` stayed as a fallback that was not needed; V8 would have doubled the
installer.

**Consequences.** An endless loop, a memory bomb or a fault in the engine ends that process, not the terminals, and the vault
key is never in its memory. It is not a sandbox of the operating system: a flaw in QuickJS would give code the rights of the
user. Compatibility has no end, so an unsupported call fails and says its name instead of returning `undefined`, and
`dev/newman-parity.mjs` records what Newman answers for the same scripts.

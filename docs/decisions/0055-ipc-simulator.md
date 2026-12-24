# 0055: Development-only IPC simulator

**Context.** The UI has to be seen and tested without the core or servers.

**Decision.** `dev/` has its own Vite entry and configuration. It installs a fake core in `__TAURI_INTERNALS__` and loads the
same `src/main.ts`. The app's code does not know it exists.

| Command | Use |
|---|---|
| `pnpm dev:mock` | UI at 127.0.0.1:1421. Parameters: `theme`, `locale`, `state`, `empty`, `transfers`, `nogpu` |
| `pnpm smoke` | Complete flows in a real browser |
| `pnpm shots` | Regenerates `docs/screenshots/` |
| `pnpm measure` | Measures the grid and idle work (serve the build first with `dev/serve-csp.mjs`) |

**Consequence.** `pnpm check:bundle` looks for marks of the simulator in `dist/`. The simulator does not prove the integration
with the core: it follows the types of the contract, not the real behaviour.

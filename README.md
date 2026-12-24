# Hostdeck

SSH terminal, files over SFTP or FTP and a database client in a single desktop app, organised by **host**: save the server
once and open terminal, files and databases from it. A database only reachable from the server opens through an SSH tunnel.

![Host deck](docs/screenshots/deck-dark.png)

- **Terminal:** tabs and panes, WebGL with fallback, local, remote and SOCKS5 tunnels, snippets on several hosts, jump hosts.
- **Files:** two panes, a queue with pause and resume, editing that warns about changes on the server, folder comparison.
- **Databases:** MySQL/MariaDB, PostgreSQL and SQLite, with transactional editing, export, import, EXPLAIN and dump/restore.
- **Security:** data encrypted with a master password (Argon2id, XChaCha20-Poly1305), a changed server key is blocked,
  typed confirmation for destructive database commands.
- **Import:** `~/.ssh/config`, WinSCP sessions and DBeaver connections, with passwords and tunnels.
- **Optional sync**, end-to-end encrypted: local folder, S3, WebDAV, SFTP, Google Drive, Dropbox and OneDrive.

The UI is available in English and Brazilian Portuguese. The images use sample data.

## Development

Requirements: stable Rust, Node 24, pnpm 10 and the [Tauri prerequisites](https://tauri.app/start/prerequisites/).

```
pnpm install
pnpm tauri dev       # the full app
pnpm dev:mock        # only the UI, with simulated data
pnpm tauri build     # installer for the current system
```

`HOSTDECK_DATA_DIR` changes the data folder and `HOSTDECK_LOG` (e.g. `info`) turns on logging to stderr.

### Tests

```
cargo test --workspace
pnpm typecheck && pnpm lint && pnpm test

docker compose -f docker/compose.yml up -d --build
cargo test --workspace -- --ignored
node dev/e2e.mjs <path to hostdeck.exe>       # the real app, Windows only
```

On Windows with Docker inside WSL, the SSH port may hang under heavy traffic: see
[ADR 0034](docs/decisions/0034-tests-and-wsl-forwarding.md).

## Architecture

| Folder | Role |
|---|---|
| `crates/core` | models, errors, logical clock and contracts; generates the TypeScript types |
| `crates/vault` | key derivation and encryption |
| `crates/store` | local SQLite encrypted per record and per-field merge |
| `crates/ssh` | connections, terminal, tunnels |
| `crates/transfer` | SFTP, FTP/FTPS and the transfer queue |
| `crates/db` | drivers, execution, introspection, editing |
| `crates/sync` | providers and protocol |
| `crates/import` | importing from WinSCP and DBeaver |
| `src-tauri` | commands, events and lifecycle; a thin layer |
| `src` | Vue UI; `src/ipc/commands.ts` is the contract |
| `dev` | IPC simulator and browser tests, outside the bundle |

The frontend only presents and sends intentions: connections, secrets and rules live in Rust. Decisions are in
[`docs/decisions`](docs/decisions), the sync protocol in [`docs/sync-protocol.md`](docs/sync-protocol.md), design in
[`docs/design.md`](docs/design.md), OAuth in [`docs/oauth-setup.md`](docs/oauth-setup.md) and releases in
[`docs/release.md`](docs/release.md). Measurements are in [`docs/performance.md`](docs/performance.md).

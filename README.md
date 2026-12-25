# Hostdeck

SSH terminal, files over SFTP or FTP and a database client in a single desktop app, organised by **host**: save the server
once and open terminal, files and databases from it. A database only reachable from the server opens through an SSH tunnel.

![Host deck](docs/screenshots/deck-dark.png)

- **Terminal:** tabs and panes, command blocks and profiles for local shells, images pasted as files, local, remote and SOCKS5 tunnels, snippets on several hosts, jump hosts.
- **Files:** two panes, a queue with pause and resume, editing that warns about changes on the server, folder comparison.
- **Remote access:** VNC and RDP screens in a tab, X11 windows, Telnet and serial terminals.
- **Databases:** MySQL/MariaDB, PostgreSQL, SQLite, SQL Server, Oracle, ClickHouse, MongoDB and Redis. Transactional editing, import,
  EXPLAIN and dump/restore where the database allows it.
- **APIs:** a client for HTTP, WebSocket and gRPC that opens Postman, OpenAPI, Swagger, Insomnia and Bruno files, runs Postman
  scripts and can send a request from inside a host. Collections can live in a git folder.
- **Containers:** Docker and Podman on this computer, in WSL and on the hosts: start, stop, logs, terminal, CPU and memory, images,
  volumes and networks.
- **Notes:** Markdown with links, backlinks, search, graph, canvas and bases, compatible with Obsidian vaults. Shell and SQL
  blocks run on your hosts and databases.
- **Dashboards:** Grafana, Prometheus, New Relic, SigNoz, the clouds, the hosts and the databases on one screen, and a path from
  an error to its trace, its logs and the server.
- **Security:** data encrypted with a master password (Argon2id, XChaCha20-Poly1305), a changed server key is blocked,
  typed confirmation for destructive database commands.
- **Keys:** tokens, API keys and passwords by project, with search, one-time codes and a password generator.
- **Import:** `~/.ssh/config`, WinSCP sessions and DBeaver connections, with passwords and tunnels; keys from `.env`, Bitwarden
  and 1Password; Obsidian vaults.
- **Optional sync**, end-to-end encrypted: local folder, S3, WebDAV, SFTP, Google Drive, Dropbox and OneDrive.

The UI is available in English and Brazilian Portuguese. The images use sample data.

## Download

| System | Latest version |
|---|---|
| Windows 10 or later (x64) | [Installer](https://github.com/victorscatolon/hostdeck/releases/latest/download/Hostdeck-windows-x64-setup.exe) |
| macOS (Apple Silicon and Intel) | [DMG](https://github.com/victorscatolon/hostdeck/releases/latest/download/Hostdeck-macos-universal.dmg) |
| Linux (x64) | [AppImage](https://github.com/victorscatolon/hostdeck/releases/latest/download/Hostdeck-linux-x64.AppImage), [deb](https://github.com/victorscatolon/hostdeck/releases/latest/download/Hostdeck-linux-x64.deb), [rpm](https://github.com/victorscatolon/hostdeck/releases/latest/download/Hostdeck-linux-x64.rpm) |

The app tells you when there is a new version. All versions are in the
[releases](https://github.com/victorscatolon/hostdeck/releases).

The installers do not have a Windows or Apple certificate yet, so the system warns the first time:

- **Windows:** in the SmartScreen notice, choose **More info** and then **Run anyway**.
- **macOS:** try to open the app once, then choose **Open Anyway** in System Settings → Privacy & Security.

> **Status:** early versions. Google Drive, Dropbox and OneDrive have only been tested against a local server, not with real
> accounts.
> New Relic, SigNoz, Google Cloud, Azure and AWS have only been tested with recorded answers, not with real accounts.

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
pnpm typecheck && pnpm lint && pnpm test
pnpm build                                    # the app crate needs the dist folder
cargo test --workspace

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
| `crates/desktop` | VNC and RDP |
| `crates/transfer` | SFTP, FTP/FTPS and the transfer queue |
| `crates/db` | drivers, execution, introspection, editing |
| `crates/sync` | providers and protocol |
| `crates/notes` | notes: index, links, search, graph, bases |
| `crates/containers` | Docker and Podman |
| `crates/observe` | dashboards, connectors for observability tools, host metrics |
| `crates/import` | importing from WinSCP, DBeaver and Obsidian |
| `src-tauri` | commands, events and lifecycle; a thin layer |
| `src` | Vue UI; `src/ipc/commands.ts` is the contract |
| `dev` | IPC simulator and browser tests, outside the bundle |

The frontend only presents and sends intentions: connections, secrets and rules live in Rust. Start with
[`docs/architecture.md`](docs/architecture.md); the [documentation index](docs/README.md) lists the rest, including the
security model, the sync protocol and the decision records.

## Contributing

Bug reports and pull requests are welcome. [CONTRIBUTING.md](CONTRIBUTING.md) explains the branches (gitflow), the commit
format (Conventional Commits) and the checks to run. Report vulnerabilities privately, as described in
[SECURITY.md](SECURITY.md).

## License

[MIT](LICENSE)

<h1>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/brand/portopus-logo-dark.svg">
    <img alt="Portopus" src="docs/brand/portopus-logo-light.svg" width="420">
  </picture>
</h1>

**All your servers, within arm's reach.** · [portopus.dev](https://portopus.dev)

SSH terminal, files, databases, APIs, dashboards and notes in a single app, organised by **host**: save the server once
and open everything from it. A database only reachable from the server opens through an SSH tunnel.

The name joins *port* and *octopus*: one app with an arm for each thing you do on a server.

**[Download the latest version](https://github.com/victorscatolon/portopus/releases/latest)** ·
[All releases](https://github.com/victorscatolon/portopus/releases) · [Changelog](CHANGELOG.md)

![A tour of the modules: hosts, terminal, files, databases, containers, APIs, dashboards, AI agents, remote access, keys and notes](docs/screenshots/tour.gif)

## Download

| System | Requirements | Download |
|---|---|---|
| **Windows** | Windows 10 or later, x64 | [Installer (.exe)](https://github.com/victorscatolon/portopus/releases/latest/download/Portopus-windows-x64-setup.exe) |
| **macOS** | Apple Silicon or Intel | [Disk image (.dmg)](https://github.com/victorscatolon/portopus/releases/latest/download/Portopus-macos-universal.dmg) |
| **Linux**, any distribution | x64 | [AppImage](https://github.com/victorscatolon/portopus/releases/latest/download/Portopus-linux-x64.AppImage) |
| **Debian, Ubuntu** | x64 | [Package (.deb)](https://github.com/victorscatolon/portopus/releases/latest/download/Portopus-linux-x64.deb) |
| **Fedora and derivatives** | x64 | [Package (.rpm)](https://github.com/victorscatolon/portopus/releases/latest/download/Portopus-linux-x64.rpm) |
| **Android** | Android 8 or later, 64-bit | [APK](https://github.com/victorscatolon/portopus/releases/latest/download/Portopus-android-arm64.apk) |

The links always point to the latest version, and the app tells you when there is a new one.

The installers do not have a Windows or Apple certificate yet, so the system warns the first time:

- **Windows:** in the SmartScreen notice, choose **More info** and then **Run anyway**.
- **macOS:** try to open the app once, then choose **Open Anyway** in System Settings → Privacy & Security.
- **Android:** allow your browser to install apps when the system asks. To update, download the new APK and open it.

> **Coming from Hostdeck?** It is the same app with a new name, and your vault opens as before.

> **Status:** early versions. Google Drive, Dropbox and OneDrive have only been tested against a local server, not with real
> accounts.
> New Relic, SigNoz, Google Cloud, Azure and AWS have only been tested with recorded answers, not with real accounts.
> Jira, Azure DevOps and Trello have only been tested with recorded answers, not with real accounts.
> The Android app has only been tested in an emulator.
> Of the AI agents, only Claude Code has been tried; the steps for the others come from their documentation.

## Modules

- **Terminal:** tabs and panes, command blocks and profiles for local shells, images pasted as files,
  local, remote and SOCKS5 tunnels, snippets on several hosts, jump hosts.
- **Files:** two panes, a queue with pause and resume, editing that warns about changes on the server, folder comparison.
- **Databases:** MySQL/MariaDB, PostgreSQL, SQLite, SQL Server, Oracle, ClickHouse, MongoDB and Redis. Transactional editing, import,
  EXPLAIN and dump/restore where the database allows it.
- **APIs:** a client for HTTP, WebSocket and gRPC that opens Postman, OpenAPI, Swagger, Insomnia and Bruno files, runs Postman
  scripts and can send a request from inside a host. Collections can live in a git folder.
- **Dashboards:** Grafana, Prometheus, New Relic, SigNoz, the clouds, the hosts and the databases on one screen, and a path from
  an error to its trace, its logs and the server.
- **Git:** pull requests, conversations, changes, pipelines and issues of GitLab, GitHub, Gitea and Forgejo in one place, starting with
  what waits for you. You approve, answer and merge without opening the site.
- **Boards:** Jira, Azure DevOps and Trello, with several accounts side by side. Move cards through the workflow, create, edit and
  comment, see your cards from every account, get news and start the branch of a card.
- **Notes:** Markdown with links, backlinks, search, graph, canvas and bases, compatible with Obsidian vaults. Shell and SQL
  blocks run on your hosts and databases.
- **AI agents:** an MCP server for Claude, ChatGPT, Cursor and others to use your hosts, databases, notes, APIs, dashboards and
  boards. You choose what they may read or change, approve the changes and see everything they do.
- **Keys:** tokens, API keys and passwords by project, with search, one-time codes and a password generator.
- **Containers:** Docker and Podman on this computer, in WSL and on the hosts: start, stop, logs, terminal, CPU and
  memory, images, volumes and networks.
- **Remote access:** VNC and RDP screens in a tab, X11 windows, Telnet and serial terminals.

On Android there are no local or serial terminals, X11, MCP server, external editors nor containers of the device itself.

And in all of them:

- **Security:** data encrypted with a master password (Argon2id, XChaCha20-Poly1305), a changed server key is blocked,
  typed confirmation for destructive database commands.
- **Import:** `~/.ssh/config`, WinSCP sessions and DBeaver connections, with passwords and tunnels; keys from `.env`, Bitwarden
  and 1Password; Obsidian vaults.
- **Optional sync**, end-to-end encrypted: local folder, S3, WebDAV, SFTP, Google Drive, Dropbox and OneDrive.

The UI is available in English and Brazilian Portuguese.

## Screenshots

The images use sample data. The rest are in [docs/screenshots](docs/screenshots).

| | |
|---|---|
| **Terminal**<br>[![Terminal](docs/screenshots/terminal-split.png)](docs/screenshots/terminal-split.png) | **Files**<br>[![Files](docs/screenshots/files-dark.png)](docs/screenshots/files-dark.png) |
| **Databases**<br>[![Databases](docs/screenshots/database-dark.png)](docs/screenshots/database-dark.png) | **APIs**<br>[![APIs](docs/screenshots/api-dark.png)](docs/screenshots/api-dark.png) |
| **Dashboards**<br>[![Dashboards](docs/screenshots/dashboard-dark.png)](docs/screenshots/dashboard-dark.png) | **Notes**<br>[![Notes](docs/screenshots/notes-dark.png)](docs/screenshots/notes-dark.png) |
| **Keys**<br>[![Keys](docs/screenshots/keys-dark.png)](docs/screenshots/keys-dark.png) | **Containers**<br>[![Containers](docs/screenshots/containers.png)](docs/screenshots/containers.png) |
| **AI agents**<br>[![AI agents](docs/screenshots/agents-dark.png)](docs/screenshots/agents-dark.png) | **Approval of a change**<br>[![Approval of a change](docs/screenshots/agents-request.png)](docs/screenshots/agents-request.png) |

## Development

Requirements: stable Rust, Node 24, pnpm 10 and the [Tauri prerequisites](https://tauri.app/start/prerequisites/).

```
pnpm install
pnpm tauri dev       # the full app
pnpm dev:mock        # only the UI, with simulated data
pnpm tauri build     # installer for the current system
```

`PORTOPUS_DATA_DIR` changes the data folder and `PORTOPUS_LOG` (e.g. `info`) turns on logging to stderr.

### Tests

```
pnpm typecheck && pnpm lint && pnpm test
pnpm build                                    # the app crate needs the dist folder
cargo test --workspace

docker compose -f docker/compose.yml up -d --build
cargo test --workspace -- --ignored
node dev/e2e.mjs <path to portopus.exe>       # the real app, Windows only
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
| `crates/api` | API client: collections, sending requests, runner |
| `crates/formats` | reading and writing Postman, OpenAPI and other API formats |
| `crates/http` | HTTP, WebSocket and gRPC engine of the API client |
| `crates/script` | runs the Postman scripts |
| `crates/notes` | notes: index, links, search, graph, bases |
| `crates/containers` | Docker and Podman |
| `crates/observe` | dashboards, connectors for observability tools, host metrics |
| `crates/boards` | boards of Jira, Azure DevOps and Trello |
| `crates/mcp` | server for the AI agents |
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

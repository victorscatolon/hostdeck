# Hostdeck: build prompt

You are a senior Rust, Tauri and frontend engineer. Build **Hostdeck**, a desktop app that brings together in a single lightweight tool:

1. **SSH terminal** (like Termius)
2. **SFTP file manager** (like WinSCP)
3. **Database client** (like DBeaver)

The central idea is the **host**. The user saves the server once and, from it, opens terminal, files and databases without repeating credentials. A database only reachable from the server opens through an automatic SSH tunnel.

Use the apps mentioned only as a functional reference. Do not copy code, icons or visual identity.

## 1. How to work

- Work **one phase at a time**, in the order of section 10. At the end of each phase, run the tests, show what works and stop for my approval.
- Before coding, present a short plan with the folder structure and the dependencies. Check in the official documentation the current stable version and the maintenance status of each one.
- If a library suggested here is abandoned or does not fit, propose another and explain why.
- No mocks, buttons without a function or hidden `TODO`s in a delivered phase. Whatever is left out must be said clearly.
- Record important decisions in `docs/decisions/`.

## 2. Stack

| Layer | Choice |
|---|---|
| App shell | Tauri 2 |
| Core | Rust + Tokio |
| Frontend | Vue 3 (`<script setup>`), strict TypeScript, Vite, Pinia |
| Styling | Tailwind CSS + headless components (Reka UI) |
| Terminal | xterm.js with the WebGL addon |
| SQL and file editor | CodeMirror 6 |
| SSH / SFTP | `russh` + `russh-sftp` |
| Databases | `sqlx` (MySQL/MariaDB, PostgreSQL, SQLite) |
| Local data | SQLite |
| Storage for sync | Apache OpenDAL |
| System keychain | `keyring` |

Platforms: Windows, macOS and Linux. Do not use Electron or heavy UI libraries.

## 3. Architecture

A Cargo workspace with separate crates, testable without the UI:

```
hostdeck/
  crates/
    core/      # models, errors, events
    vault/     # encryption and secrets
    store/     # local SQLite and migrations
    ssh/       # connections, PTY, tunnels
    transfer/  # SFTP and transfer queue
    db/        # drivers, introspection, queries
    sync/      # providers and conflict resolution
  src-tauri/   # commands and permissions; a thin layer
  src/         # Vue frontend
```

Rules:
- Every connection, encryption and business rule lives in Rust. The frontend only presents and sends intentions.
- Saved secrets are never returned to the frontend, except when the user explicitly asks to reveal one of them.
- High-volume data (terminal output, query rows, progress) uses **Tauri Channels**, in batches and preferably binary, with backpressure. Do not use global events for that.
- Terminal, SFTP and tunnels of the same host reuse the SSH connection when possible.
- Database drivers implement a common trait, to allow new databases later.
- Every long operation can be cancelled.
- Generate the TypeScript types from Rust (`specta` or `ts-rs`).

## 4. Features

### 4.1 Hosts
- Nested groups, tags, colour, favourites, search and environment (dev, staging, production).
- Authentication by password, private key with passphrase, SSH agent and keyboard-interactive (2FA).
- Jump host / ProxyJump, keepalive and automatic reconnection.
- Import of `~/.ssh/config`.
- Identities reusable between hosts.
- Server key verification: confirm on the first connection and **block with a clear alert if it changes**.

### 4.2 Terminal
- Tabs and split panes, scrollback search, clickable links, configurable themes and fonts.
- Snippets with variables, runnable on one or several hosts after confirming the list of targets.
- Local, remote and dynamic (SOCKS5) port forwarding, with a panel of active tunnels.
- Local terminal.
- Warning when pasting multi-line content.

### 4.3 Files
- Two panes (local/remote and remote/remote), with drag and drop, including from the operating system.
- Transfer queue with configurable parallelism, pause, resume, retry, speed and remaining time.
- Upload to a temporary file followed by a rename, when the server allows it, so as not to leave a corrupted file.
- Edit a remote file in the app or in an external editor with upload on save, warning if it changed on the server.
- Permissions, rename, create, delete, search and hidden files.
- Compare and synchronize folders, always with a preview of the changes.
- An "open terminal in this folder" button.

### 4.4 Databases
- MySQL/MariaDB, PostgreSQL and SQLite in the MVP. SQL Server, Redis, MongoDB and ClickHouse come later.
- Direct connection or through an SSH tunnel of a saved host, with TLS support.
- Tree of schemas, tables, views, columns, indexes, keys and procedures, loaded on demand.
- SQL editor with several tabs, schema-based autocomplete, formatting, history and saved queries.
- Run a selection or a script, cancel the query **on the server** and see time and affected rows.
- Virtualised grid with sorting, filtering, copying and cell editing. Edits stay pending, with an SQL preview before applying them in a transaction.
- Editing only when there is a primary or unique key. Without one, the grid is read-only.
- Export CSV, JSON and SQL by streaming; import CSV.
- View `EXPLAIN`.
- Preserve the precision of `BIGINT` and `DECIMAL`: never convert them to JavaScript's `number`.

### 4.5 Integration between the three
- Command palette (`Ctrl/Cmd+K`) to search hosts, databases, snippets and actions.
- Workspaces that save and restore tabs and panes.
- Click a remote `.sql` and run it on a chosen database.
- Database dump and restore between host and local machine, with progress.

### 4.6 Production protection
- Production connections have a permanent visual indication.
- `UPDATE`/`DELETE` without `WHERE`, `DROP` and `TRUNCATE` require typed confirmation.
- Read-only mode per connection, also applied to the database session when supported.

## 5. Synchronization

The app is **local-first**: it works completely offline and without an account. Sync is optional, and the user chooses where to keep the data.

### Providers
- S3 and compatibles (AWS, Cloudflare R2, Backblaze B2, MinIO), with a custom endpoint
- Google Drive, Dropbox and OneDrive (OAuth with PKCE in the system browser)
- WebDAV / Nextcloud
- SFTP, including on a host already saved
- Local folder, for iCloud Drive, Syncthing and the like
- Manual export and import of an encrypted file

A `SyncProvider` trait abstracts all of them. For OAuth, leave the client IDs in configuration and tell me how to register them.

### Protocol
- **Mandatory end-to-end encryption.** The provider never sees host names, IPs or credentials.
- Do not send the SQLite file. Synchronize encrypted records.
- Each device writes **only to its own prefix**, in an append-only log of immutable objects. That way, no lock is needed on the storage.
- Order with a hybrid logical clock (HLC). The merge is per field, the last write wins, and deletions use tombstones.
- Keep the losing version in relevant conflicts and allow restoring it.
- Create periodic snapshots and compact without breaking devices that were offline for a long time.
- Version the format. An old client must not corrupt new data.
- Synchronize on opening, after changes (with debounce), at a configurable interval and manually.
- Allow switching providers by migrating the data, and listing or removing devices. Explain in the UI that removing a device does not delete what it already downloaded, and offer key rotation.

### What syncs
Hosts, groups, identities, database connections, snippets, saved queries, themes, shortcuts and preferences. Passwords and private keys have a separate option, **off by default**. Terminal history, query results and caches never sync.

## 6. Security

- Master password with Argon2id, protecting a random data key. Changing the password re-encrypts only that key.
- Data encrypted with XChaCha20-Poly1305, a unique nonce per record and the record identifier as authenticated data.
- Optional unlocking through the system keychain, and locking on inactivity.
- Recovery kit generated on creation. Warn that, without the password and without the kit, the data cannot be recovered.
- Wipe secrets from memory (`zeroize`) and never write them to logs, errors or reports.
- Restrictive CSP, minimal Tauri permissions and no remote content in the WebView.
- Optional clearing of the clipboard after copying a password.
- No telemetry by default.
- Use established cryptographic libraries. Do not invent algorithms.

## 7. Performance and GPU

The GPU is for **drawing the UI**. SSH, SFTP and queries depend on network, disk and CPU, and stay in async Rust.

- Terminal rendered with WebGL, with automatic fallback if the context fails or is lost.
- Result grid on a virtualised canvas, drawing only the visible cells. Keep selection, keyboard and accessibility.
- Animations only with `transform` and `opacity`. Avoid blur on large areas.
- "GPU acceleration" option: automatic or off.
- Limit WebGL contexts: release those of hidden tabs.
- Test on WebView2, WKWebView and WebKitGTK. Linux deserves special attention regarding WebGL.

Targets, measured on a release build with the hardware stated:

| Metric | Target |
|---|---|
| Startup until the UI is usable | less than 1 s |
| Idle memory, adding up the WebView processes | less than 200 MB |
| Installer (without embedding the WebView) | less than 20 MB |
| Grid scrolling with 100 thousand rows | 60 fps |
| Idle CPU | close to 0% |

Paginate or stream the results; never load a whole table into memory. Create benchmarks and report the real numbers, even when the target is not met.

## 8. Interface

A precise and calm control panel, dense without being cluttered, for whoever spends the day in it.

- **Layout:** collapsible sidebar with the hosts, central area with tabs and splittable panes, and a status bar with connection, latency, tunnels, transfers and sync.
- **Visual concept:** a "deck" of hosts. Each host is a compact card with state, environment and three direct actions: terminal, files and database.
- **Colours:** light and dark themes, slightly tinted neutrals and a single accent colour. Red and amber are reserved for danger and production.
- **Typography:** a legible sans for the UI and a mono for terminal, SQL and data. Fonts embedded in the app.
- **Avoid:** purple gradients, glassmorphism, heavy shadows, cards inside cards and emojis as icons.
- Full keyboard use, configurable shortcuts, visible focus, WCAG AA contrast and respect for `prefers-reduced-motion`.
- Designed empty, loading and error states. Errors say what happened and what to do.
- Languages: Brazilian Portuguese and English, with i18n from the start.

Before the final screens, present the design tokens and the main screen for me to approve.

## 9. Quality

- Unit tests for the vault, the sync merge and the detection of dangerous SQL.
- Integration tests with Docker: OpenSSH, MySQL, PostgreSQL and MinIO.
- Sync test with three simulated devices, concurrent edits, wrong clocks and crashes in the middle of sending, checking that all converge.
- `clippy` without warnings, `cargo audit`, ESLint and type checking in CI.
- No `unwrap()` in production paths.
- Build scripts for the three systems, signed automatic updates and code signing instructions.
- README with installation, development and architecture.

## 10. Phases

1. **Foundation:** workspace, design tokens, main screen, SQLite, vault and CI.
2. **SSH:** hosts, authentication, known hosts, terminal with WebGL, tabs and panes.
3. **Files:** SFTP, two panes, transfer queue and remote editing.
4. **Databases:** MySQL, PostgreSQL, SQLite, tunnel, editor, grid and export.
5. **Sync:** protocol, local folder and S3 first; then WebDAV, SFTP and OAuth providers.
6. **Integration:** command palette, workspaces, snippets, dump/restore and production protection.
7. **Launch:** performance, accessibility, installers and automatic updates.
8. **After launch:** Android and iOS with their own UI, starting with hosts, terminal and sync; new databases.

Keep the core crates compatible with mobile from phase 1.

A phase is ready when its functions run end to end against real services in Docker, the tests pass and no known error is omitted.

## Start now

Do the complete development of the project with parallel agents to help you. You will act as tech lead, testing, validating, putting the code together and guaranteeing quality. Do not stop until it is finished.

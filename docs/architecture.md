# Architecture

Portopus is a Tauri 2 app for desktop and Android: a Rust core and a Vue 3 interface in the system WebView. The central record is the
**host**: terminal, files, tunnels and databases all start from a saved host and reuse its connection when they can.

## Principles

- Connections, encryption and rules live in Rust. The frontend presents state and sends intentions.
- Saved secrets do not go back to the frontend, except when the user asks to reveal one ([security.md](security.md)).
- The app is local-first: it works offline and without an account. Sync is optional.
- High-volume data is streamed in batches, with backpressure. A table or a file is never loaded whole just to be shown or
  copied; the text editor is the exception, with a size limit.
- The library crates know nothing about Tauri or the UI, so they can be tested on their own. What only exists on a desktop
  (system keychain, local terminal, external editor) is behind a Cargo feature, and the Android build goes without it ([ADR 0160](decisions/0160-android.md)).

## Crates

| Folder | Responsibility | Depends on |
|---|---|---|
| `crates/core` | Models, errors, logical clock and the traits other crates share. Source of the TypeScript types | — |
| `crates/vault` | Key derivation, encryption, recovery kit, system keychain, one-time codes, password generator. No other I/O | core |
| `crates/store` | Local SQLite: encrypted records, per-field merge, outbox, query and command history, accepted server keys | core, vault |
| `crates/ssh` | Connection pool, authentication, host keys, terminals (remote and local), tunnels, `~/.ssh/config` | core |
| `crates/desktop` | VNC and RDP: login, decoding, shared screen, input, `.rdp` files | core |
| `crates/transfer` | Local, SFTP and FTP/FTPS files, transfer queue, folder comparison, external editing | core |
| `crates/db` | MySQL/MariaDB, PostgreSQL, SQLite, SQL Server, Oracle, ClickHouse, MongoDB and Redis: sessions, SQL analysis, editing, export, import, dump | core |
| `crates/sync` | Sync engine, scheduler, storage providers, OAuth, backup file | core, vault, store |
| `crates/import` | Reads WinSCP sessions, DBeaver connections, `.env` files, Bitwarden and 1Password exports and Obsidian vaults into the store; writes a notebook to a folder | core, vault, store, notes |
| `crates/notes` | Notes: in-memory index, links and renaming, search, graph, bases and canvas | core, store |
| `crates/http` | HTTP/1.1, HTTP/2, WebSocket, server-sent events and gRPC over a direct stream, a proxy or a host. Authentication schemes, cookies, TLS | core |
| `crates/script` | The process that runs JavaScript, the `pm` object and its limits | core |
| `crates/formats` | Reads and writes Postman, OpenAPI, Swagger, Insomnia, OpenCollection, HAR, `.http` files and cURL; code for other languages. No I/O, except for Postman v3 folders | core |
| `crates/api` | API client: index, variables, sending, runner, history, linked folders | core, store, http, script, formats |
| `crates/containers` | Docker and Podman: finding them, containers, logs, images, volumes and networks | core |
| `crates/client` | HTTP with the token of an account, only to its origin: observability, Git and boards | core |
| `crates/observe` | Observability: connectors for other tools, host metrics over SSH, shared queries, dashboard files, tools for agents | core, client |
| `crates/forge` | Git services (GitLab, GitHub, and Gitea or Forgejo): pull requests, conversations, pipelines and what asks for attention | core, client |
| `crates/boards` | Boards of Jira, Azure DevOps and Trello: cards, moves through a workflow, news, what the agents do in them | core, client |
| `crates/mcp` | Server for the AI agents: protocol, HTTP, the process they start, definitions of the tools, persistent shell | core, observe |
| `src-tauri` | Commands, events, app state and lifecycle. Connects the crates to each other | all |
| `src` | Vue interface | the IPC contract |
| `dev` | IPC simulator and browser tests, outside the production bundle | `src` |

`transfer`, `db`, `sync`, `http`, `observe` and `containers` do not depend on `ssh`. They use the `SshChannels` trait from `crates/core/src/ssh.rs` (open a
subsystem, open a TCP stream, run a command), which `ssh` implements. Decisions only the user can make, such as accepting a
new server key or answering a 2FA prompt, go through the `SshDelegate` trait, implemented in `src-tauri/src/delegate.rs`.

In `src-tauri/src`:

- `state.rs`: `AppState`, with everything that is open, and `Connector`, which opens connections from saved records;
- `resolve.rs`: turns a record into a target ready to connect, reading its secrets from the vault;
- `events.rs`: background tasks, low-volume events and the inactivity lock;
- `commands/`: one file per area, thin wrappers over the crates.

## The boundary between frontend and core

`src/ipc/commands.ts` is the contract: one typed function per Tauri command, with the same name in snake_case. The types in
`src/ipc/bindings/` are generated from `crates/core` by `ts-rs`; do not edit them. A test in
`src-tauri/src/commands/mod.rs` fails if the contract and the registered commands differ.

Data crosses in three ways:

- **Commands** for requests and answers. A failure is always an `AppError` with a stable `code`, which the UI translates, and
  a technical `message` without secrets.
- **Channels** for streams: terminal output, query results, transfers, file search, snippet results and progress. Terminal
  output goes as raw bytes; the rest is JSON.
- **Events** for low-volume state: vault, changed records, connections, prompts, tunnels, sync status and external edits. They
  are listed in `AppEvents`.

Commands that take an `opId` can be cancelled with `op_cancel`; queries, transfers and terminals have their own command.
Cancellation reaches the crates as a `CancellationToken`. Not every wait can be cancelled from the interface yet: opening a
terminal or a database, a sync and an OAuth login end by themselves or by timeout.

In the frontend, Pinia stores (`src/stores`) hold the state, `src/lib` has the logic without components (layout tree, grid,
terminal session, SQL), and `src/views` has the panes and pages.

## How data flows

**Unlocking and saving.** The password unlocks the vault, and the data key stays in memory inside `Store`. Saving an entity
encrypts it as a record with one clock per field and emits `entities:changed`. If sync is on, the same transaction adds the
change to the outbox.

**Connecting.** `Connector` loads the host, its identity and its jump hosts, resolves the secrets and asks `SshManager` for a
connection. There is one supervised connection per host, shared by terminals, SFTP, tunnels and databases. It is reopened
with backoff after a network failure, if the host allows it. FTP hosts have only files and their own small pool.

**Terminal.** Output is batched and sent through a channel. xterm.js acknowledges the bytes it has drawn (`terminal_ack`), and
the core stops reading from the server while too many are pending. See [ADR 0023](decisions/0023-terminal-backpressure.md).

A local shell starts with a script from `crates/ssh/src/shells` that marks prompt, command, result and folder.
`src/lib/blocks.ts` turns the marks into blocks, and `src-tauri/src/local.rs` answers what depends on the folder: branch, files
and completion. See ADRs [0027](decisions/0027-command-blocks.md) and [0028](decisions/0028-terminal-input-editor.md).

**Remote desktops.** The protocol draws on a copy of the screen kept in the core, and the interface receives the rectangles that
changed as bytes, in the format of `crates/desktop/src/wire.rs`. It acknowledges each frame it draws; until then the core only
marks what changed, so the next frame has the latest pixels. With an SSH host, the stream is a channel of its connection, without
a local port. See ADRs [0122](decisions/0122-remote-desktops.md), [0123](decisions/0123-vnc.md) and
[0124](decisions/0124-rdp.md).

**X11, Telnet and serial.** A host with X11 on lets its programs reach the X server of this computer through the connection of an
open terminal. Telnet and serial connections are saved apart from the hosts and use the same terminal session. See ADRs
[0120](decisions/0120-x11-forwarding.md) and [0121](decisions/0121-telnet-and-serial.md).

**Files.** `Files` hides the difference between local, SFTP and FTP behind one endpoint type. The transfer queue uses the same
endpoints, writes to a partial file and renames it at the end. See [ADR 0031](decisions/0031-safe-writes.md).

**Queries.** Each database tab is a session with one connection for the user and a helper one for the catalog and for
cancelling. With an SSH host, the session goes through a tunnel on a random local port. The core checks for dangerous
statements and for read-only mode, then streams rows until the page is full; `db_fetch_more` resumes the same stream. Values
always travel as text, so that `BIGINT` and `DECIMAL` keep their precision. See ADRs
[0040](decisions/0040-session-and-connections.md), [0041](decisions/0041-suspended-pages.md) and
[0042](decisions/0042-values-as-text.md).

**Containers.** `src-tauri/src/containers.rs` keeps the engines found on this computer, in WSL and in the hosts, and gives each one
its way in. `Engine` speaks the API of Docker over it. A page on screen holds one `container_watch`, which sends the list whenever
the engine tells of a change. See ADRs [0110](decisions/0110-containers-through-the-docker-api.md) and
[0111](decisions/0111-finding-the-container-engines.md).

**Notes.** A note is a record like the others, with the original text in it. Unlocking builds an index in the background
(names, links, tags, properties and text), which stays only in memory. The editor holds the open text and saves it after a
pause, telling the core which revision it started from; if the note changed meanwhile, on this device or through sync, the
editor merges both and asks only when they touch the same lines. Changes go out as `notes:changed`, with the ids affected.
Attachments are encrypted apart from the records, in parts, and the WebView receives them as bytes. See ADRs
[0070](decisions/0070-notes-in-the-vault.md), [0071](decisions/0071-attachments-outside-the-records.md) and
[0072](decisions/0072-markdown-in-the-editor-and-the-core.md).

**API requests.** The frontend sends the request as it is on the screen, with its collection and environment. The core resolves
variables, inheritance and secrets, runs the scripts before it, sends it, runs the scripts after it and keeps one entry in the
history. The body stays in the core, up to a limit, and the interface asks for the part it shows. Scripts run in another process
of the same executable. A collection comes from the vault or from a linked folder, and `crates/api/src/index.rs` hides which. See
ADRs [0090](decisions/0090-scripts-in-a-separate-process.md) to [0094](decisions/0094-collections-in-a-folder.md).

**Observability.** A dashboard or the Explore pane asks for a query on a saved source, a host or a database. `Observe`, in
`src-tauri/src/observe.rs`, reads the token, finds the SSH connection and hands over to the connector; `Engine` shares identical
queries and respects the limits of the source. Every connector answers in the same shapes, so the interface does not know which
tool the data came from. Automatic refresh never opens a connection. See ADRs
[0100](decisions/0100-one-contract-for-every-source.md) and [0103](decisions/0103-shared-queries.md).

**Boards.** `Boards`, in `src-tauri/src/boards.rs`, keeps the accounts ready while the vault is open. Every tool answers through the
`BoardProvider` trait, so the interface does not know which one the cards came from, and hides what `capabilities` says the tool does
not have. Cards are never saved here. A move in Jira may take several steps: the core walks them and stops when it needs the user. See
ADRs [0140](decisions/0140-boards-of-other-tools.md), [0141](decisions/0141-the-way-through-a-workflow.md) and
[0146](decisions/0146-news-of-the-boards.md).

**Sync.** The scheduler runs on startup, on unlocking, a few seconds after a change, at an interval and on request. The engine
receives, merges and sends through a `SyncProvider`. See [sync-protocol.md](sync-protocol.md).

**Locking.** Locking the vault wipes the data key, drops the index of the notes and hides the interface, but does not close open terminals, database
sessions or transfers. See [security.md](security.md#limitations).

## Where to add things

**A command**

1. Implement it in the crate it belongs to, with tests there. Types that cross the boundary go in `crates/core`, with
   `#[derive(TS)]` and `#[ts(export)]`.
2. Add the wrapper in `src-tauri/src/commands/<area>.rs` and register it in `handler()`, in `commands/mod.rs`.
3. Run `cargo test -p portopus-core` to regenerate the types, and add the function to `src/ipc/commands.ts`.
4. Answer it in the simulator, `dev/mock/ipc.ts`. Unknown commands fail there with `unsupported`.
5. Put any new text in both `src/i18n/en.ts` and `src/i18n/pt-BR.ts`.

A Tauri plugin command also needs a permission in `src-tauri/capabilities/`: `main.json` for every system, `desktop.json` or `mobile.json` for one
kind. Keep those lists minimal.

**A field in a saved record.** Add it to the struct in `crates/core/src/model.rs`. The struct has to accept data without the
field: use `#[serde(default)]`, on the struct or on the field. Records from other versions pass through sync.

**Something of Android.** What only the system can do goes in `DevicePlugin.kt`, in `src-tauri/gen/android`, and is called from
`src-tauri/src/mobile.rs`. The interface asks `isAndroid`, `compact` and `isTouch` in `src/lib/platform.ts`, and choosing or
saving a file goes through `src/lib/dialog.ts`. The simulator opens as a phone with an Android user agent and a narrow window.

**An error code.** Add it to `ErrorCode` in `crates/core/src/error.rs`, to `ERROR_CODES` in `src/lib/errors.ts` and to
`errors` in both languages.

**A database.** Extend `DbDriver` and implement the `Driver` and `Conn` traits in `crates/db/src/driver/`. Say how its scripts
are split in `lexer.rs` and which commands are dangerous in `analyze.rs`. In the interface, add it to `src/lib/engines.ts`,
`query-language.ts` and `brands.ts`. See [ADR 0063](decisions/0063-more-database-engines.md).

**Markdown syntax for notes.** The editor and the reading view use the Lezer extensions in `src/lib/notes/markdown/`; the
index uses `crates/notes/src/parse.rs`. Add a case to `crates/notes/tests/fixtures/`, which both sides test against. A block
with its own component goes in `src/lib/notes/markdown/blocks.ts`.

**A format of API collections.** Read it into the `Document` of `crates/formats` and teach `detect.rs` to recognise it. Whatever has no
equivalent becomes a note of the import report. Add the damaged input test that the other formats have.

**A tool for the AI agents.** Describe it in `crates/mcp/src/tools.rs` and implement it in `src-tauri/src/mcp`: find the item with
the functions of `access.rs`, which check the permission, and call `Call::approve` before any change. Test it in
`src-tauri/src/mcp/tests.rs`, which runs the core without a window.

**An observability source.** Implement `TelemetrySource` in `crates/observe/src/connectors/`, add a variant to `SourceKind`, its
line in `connect` and `capabilities` (`crates/observe/src/source.rs`), and its fields in the source dialog. Requests go through
`crates/client`, which keeps the token in the origin of the source. Test it with recorded answers (`testing.rs`) and, when there is an
image, against a real server in `docker/compose.yml`.

**A tool with boards.** Implement `BoardProvider` in `crates/boards/src/connectors/`, add a variant to `BoardTool`, and its line in
`connect` and `capabilities` (`crates/boards/src/provider.rs`). In the interface, add it to `src/lib/boards/accounts.ts`. `holds` has to be
exact: it is what keeps the AI agents inside the boards the user allowed. Test it with recorded answers.

**A sync provider.** Implement `SyncProvider` (create, read, list, delete) in `crates/sync/src/provider/`, add a variant to
`SyncProviderConfig` and to `SavedSyncConfig` in `crates/store`, and a form in `src/components/SyncProviderForm.vue`. Never
derive `Serialize` for the configuration: it carries credentials.

## Not implemented

Part of the original scope, but not started: an app for iOS.

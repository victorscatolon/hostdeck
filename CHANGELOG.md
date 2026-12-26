# Changelog

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow
[Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.6.0] - 2026-12-26

Portopus now runs on **Android** 8 or newer, on 64-bit ARM. This is its first version there and it was only tried on an emulator, not on
a real phone: keep a synced copy or a backup of the vault. The app tells about new versions, which are downloaded and installed by hand.

### Added

- **Android:** an APK with the same vault, hosts, terminal, files, databases, Git, boards, dashboards, API client, notes and remote
  screens, and the same sync. It has a bar with the keys a phone lacks, opens the vault with a fingerprint or a face, and keeps
  connections and transfers going with the app away. Local and serial terminals, X11, the MCP server and external editors are
  only on the computer.

## [0.5.0] - 2026-12-26

Hostdeck is now **Portopus**, from *port* and *octopus*, with a new logo and a site: [portopus.dev](https://portopus.dev).

This version also brings the work around the servers: pull requests, boards and AI agents. The connections to GitLab, GitHub, Jira,
Azure DevOps and Trello were only tested with sample answers so far: try them first in a test project. For now, Trello asks for an
API key of your own, and the app shows how to get it.

### Added

- **Git:** a page for the pull requests, issues and pipelines of GitLab, GitHub, Gitea and Forgejo, with several accounts, also on a
  server of your own and through an SSH host. It starts with what waits for you: reviews, answers, mentions and failed pipelines.
  Read the changes, comment on a line, answer and resolve, approve, ask for changes, merge now or when the checks pass, follow
  the pipeline with its logs and run a failed job again. Open pull requests and issues without leaving the app.
- **Boards:** Jira, Azure DevOps and Trello side by side. Drag cards between columns, and the app takes the steps the workflow
  requires, asking for the fields on the way and before going through a status that means done. Create and edit cards, comment with
  mentions, handle attachments, subtasks and checklists, and see the history. "My cards" joins what is yours in every account,
  Ctrl+K finds cards, and a card can start its branch in a local repository.
- **Notices:** the app tells about review requests, mentions, comments, pipelines, cards and due dates while it is open. Each kind and
  each account can be turned off.
- **Tokens:** each service has its steps to create the token and a test of the connection, and the app warns before a token
  expires. A GitLab token can be renewed in the app.
- **AI agents:** an MCP server, off by default, with a page of its own. Claude, Claude Code, ChatGPT, Codex, Cursor, Antigravity,
  OpenCode and others can run commands and handle files on the hosts, query databases, read keys, read and write notes, send API
  requests, build dashboards, read and change cards in the boards and search logs and errors in the monitoring sources. You
  choose, item by item, what they may read or change; changes wait for your approval, and the page shows what each agent does. It
  has the steps to install in each program.

### Changed

- **Name and icon:** the app, the installers and the repository have the new name. The vault, the sync, the preferences and the
  updates keep working, and so do notes, dashboards, backups and collections written by Hostdeck.
- **Windows:** the installer removes Hostdeck after installing Portopus, without touching the data. An icon pinned to the taskbar
  has to be pinned again.
- **Linux:** the `portopus` package replaces `hostdeck`. After the update, open the app from the menu: it may not reopen by itself.
- **macOS:** an updated copy stays in the `Hostdeck.app` file, which can be renamed with the app closed.
- **Sync:** the suggested folder is now `portopus`. To connect another computer to data already there, type the old one,
  `hostdeck`.
- **Files for older versions:** Hostdeck 0.4.0 and earlier do not recognize the note links to hosts, the dashboards and the
  collection secrets written by Portopus. Update all your computers.
- **Environment variables** now start with `PORTOPUS_`. `HOSTDECK_DATA_DIR` still works.

## [0.4.0] - 2026-12-25

The sidebar in the order you want, and environments and connection strings from other programs.

### Added

- **Order by hand:** hosts, databases, remote connections, APIs and groups can be dragged in the sidebar, into a group or to
  another place in the list. Alt+Up and Alt+Down do the same from the keyboard, and "Sort by name" goes back. The deck follows the
  order, and it is synced.
- **MongoDB:** the form of a new database takes a connection string, as Atlas and Compass give it. The user and the password go to
  their own fields, and the password to the vault.
- **Environments:** they can be imported from the list of environments, for one collection or for all. Besides Postman, Insomnia and
  Bruno, it reads Hoppscotch, Thunder Client, `http-client.env.json` and `.env` files.
- **API responses:** the right button on a line of a JSON answer copies its key, its value or both.

### Changed

- Tooltips in the bars, the sidebar and the icon buttons have the look of the app, with the shortcut and, for a connection, the
  address.

### Fixed

- **macOS:** restarting to update opened the new version before the old one ended, which could leave two icons in the Dock. It
  applies to updates made from this version on; an icon already repeated has to be removed from the Dock once.

## [0.3.0] - 2026-12-25

Containers, remote desktops, and Telnet and serial terminals.

Not tried yet on real equipment: RDP to a Windows computer, VNC to macOS, serial devices, X11 with VcXsrv or XQuartz, Docker
Desktop, Podman Machine, Colima, OrbStack and Rancher Desktop. Reports are welcome in the issues.

### Added

- **Containers:** a page for Docker and Podman, on this computer, in WSL and on the hosts. Containers grouped by Compose project,
  with start, stop, restart and remove, CPU and memory, live logs, details and a terminal inside the container. Images, volumes
  and networks can be removed one by one or cleaned after seeing exactly what goes. The page only appears where an engine is
  found, and a WSL distribution that is off is never turned on just to look.
- **Remote desktops:** VNC and RDP screens in a tab, directly or through an SSH host. Keyboard, mouse, copied text, full screen,
  Ctrl+Alt+Del, view only and, where the server allows it, the size of the pane. RDP opens `.rdp` files.
- **X11:** graphical programs of a host can open windows on this computer. It is an option of each host, off by default, and needs an
  X server such as VcXsrv or XQuartz.
- **Telnet and serial terminals:** for network equipment and boards. Telnet can go through an SSH host.
- **Notes:** the font and the size of the text can be chosen in the preferences. In an open note, Ctrl+= and Ctrl+- (or the
  buttons at the top) change the size, and Ctrl+0 brings it back.

### Changed

- **Import:** a single "Import" button. Where the data comes from is chosen inside, and it is possible to go back and choose
  another source.
- **Navigation:** the side menu is grouped: what connects and is watched, what is kept to be reused and, at the bottom, sync and
  preferences. Keys and identities no longer have nearly equal icons.
- **Pages:** every page has the same layout, with the actions always at the top right, and empty pages show what to do in the
  middle. The preferences mark the section on screen.

### Fixed

- Dialogs dim what is behind them.

### Security

- **API scripts:** updated ajv, crypto-js, csv-parse, handlebars and moment, which had known vulnerabilities. In crypto-js,
  `PBKDF2` without options now uses SHA-256 and 250,000 iterations, which gives another result and may go over the time limit of
  a script. To keep the old result, pass `{ iterations: 1, hasher: CryptoJS.algo.SHA1 }`.
- **API scripts:** `csv-parse/lib/sync` keeps its options, but a last line with the wrong number of columns is now an error; it
  used to be left out without a warning.

## [0.2.0] - 2026-12-25

An API client and observability dashboards.

### Added

- **APIs:** collections of HTTP, WebSocket and gRPC requests, sent from this computer or from inside a host. Environments,
  inherited authentication (Basic, Bearer, API key, Digest, OAuth 1 and 2, AWS, Hawk, NTLM, JWT), cookies, examples, encrypted
  history and code in 21 languages and tools. Postman scripts with `pm.test`, and a runner with data files and JUnit or JSON
  reports. A collection can be kept in a folder, in the format of Postman v3, to be versioned with git.
- **API import and export:** opens Postman collections (v2.0, v2.1 and v3) and environments, OpenAPI 3.0 to 3.2, Swagger 2.0,
  Insomnia, Bruno, OpenCollection, HAR, `.http` files and cURL; saves as Postman v2.1 or v3, OpenAPI 3.1, OpenCollection, HAR or
  `.http`. A collection made from a specification can be updated when it changes.
- **Dashboards:** one screen with data from Grafana, Prometheus, Loki, Alertmanager, New Relic, SigNoz, Google Cloud, Azure, AWS,
  any JSON API, the hosts themselves over SSH (CPU, memory, disk, Docker, systemd) and the saved databases. Sources behind a
  server are reached through its SSH connection. Templates, variables, and export without tokens.
- **Explore:** from an error to its stack trace, its trace, its logs and the server. The command palette also finds applications,
  dashboards and containers by name, and the cards of connected hosts show CPU, memory and disk.

## [0.1.0] - 2026-12-24

The first published version.

### Added

- **Hosts:** a deck where each server is saved once and opens terminal, files and databases. Groups, shared identities, saved
  workspaces and custom keyboard shortcuts. Each host shows the logo of its operating system, detected on the first connection.
- **Terminal:** SSH and local terminals in tabs and panes, drawn with WebGL when available. Authentication by agent, private
  key, password or keyboard-interactive; jump hosts; snippets that run on several hosts. A side
  panel with snippets, the commands sent on each host and 31 colour themes. Pasting an image or dropping files gives their paths to the program running in
  the terminal, such as a coding agent; on a host, the files are sent there first.
- **Local terminal:** a screen with the shells found on the computer, WSL included, and profiles with folder, startup command and
  variables. Each command and its output form a block, with exit code and duration, to copy, filter, bookmark or run again; the
  end of a long command is announced. Tabs show the folder and the git branch. Optional input editor with suggestions,
  completion and history search. Ctrl+click opens a file named in the output, and typing can go to every terminal of a tab.
- **Tabs:** reopen the last closed one, keep them on the side and, optionally, find them again when the app opens. A global
  shortcut can show and hide the window.
- **Keys:** tokens, API keys, passwords and other secrets, by project and with search. Extra secret fields, expiry dates, one-time
  codes (TOTP) and a password generator. A key can be pasted into a terminal or fill a variable of a snippet, without going
  into the command history.
- **Tunnels:** local, remote and dynamic (SOCKS5).
- **Files:** two panes over SFTP, FTP and FTPS; a transfer queue with pause, resume, retry and conflict handling; search and
  permissions; editing in the app or in an external program, with a warning when the file changed on the server; folder
  comparison and synchronisation.
- **Databases:** MySQL/MariaDB, PostgreSQL, SQLite, SQL Server, Oracle, ClickHouse, MongoDB and Redis, directly or through an
  SSH tunnel. Editor with completion, history and saved queries; row editing in a transaction; EXPLAIN; export to CSV, JSON and
  SQL; CSV import; dump and restore. Editing, EXPLAIN and dump depend on the database.
  Databases have their own groups and show the logo of their engine.
- **Notes:** notebooks of Markdown notes, stored encrypted with everything else. Editor with live preview, source and reading
  views; `[[links]]`, backlinks, embeds, tags, properties, callouts, tasks, templates, daily notes, version history and a trash.
  Search with the operators of Obsidian, graph, canvas (JSON Canvas) and bases. Formulas and Mermaid diagrams. Images and other
  attachments up to 100 MB. Notes can be linked to hosts, and their shell and SQL blocks run on a host or a database.
- **Notes import and export:** an Obsidian vault comes in with its attachments and settings, and a notebook goes out as a
  folder of files.
- **Import:** hosts from `~/.ssh/config`, WinSCP sessions and DBeaver connections, with the passwords the source program does
  not protect with a master password. Keys from `.env` files, Bitwarden and 1Password.
- **Sync:** optional and end-to-end encrypted, over a local folder, S3, WebDAV, SFTP, Google Drive, Dropbox or OneDrive.
  Encrypted backup to a file.
- **Interface:** light and dark themes, plus Claude, GitHub Dark, Dracula and Ayu Dark, in English and Brazilian Portuguese.
  The licenses of the third-party software and fonts are in Preferences, under About.
- **Updates:** the app tells when there is a new version, and downloads and installs it when you ask. The automatic check can be
  turned off in Preferences, under About.

### Security

- Data is encrypted with a master password (Argon2id and XChaCha20-Poly1305), with a recovery kit, optional unlocking through
  the system keychain and automatic locking.
- A changed server key or FTPS certificate blocks the connection.
- Destructive database commands ask for a typed confirmation, and connections can be read-only.
- Copied secrets are cleared from the clipboard.

[Unreleased]: https://github.com/victorscatolon/portopus/compare/v0.6.0...develop
[0.6.0]: https://github.com/victorscatolon/portopus/releases/tag/v0.6.0
[0.5.0]: https://github.com/victorscatolon/portopus/releases/tag/v0.5.0
[0.4.0]: https://github.com/victorscatolon/portopus/releases/tag/v0.4.0
[0.3.0]: https://github.com/victorscatolon/portopus/releases/tag/v0.3.0
[0.2.0]: https://github.com/victorscatolon/portopus/releases/tag/v0.2.0
[0.1.0]: https://github.com/victorscatolon/portopus/releases/tag/v0.1.0

# Architecture decision records

Each file records one decision: why it was needed, what was chosen and what it costs. They are historical: numbers, versions
and limits are those of the moment of the decision.

## Foundation

| ADR | Decision |
|---|---|
| [0001](0001-foundation.md) | Foundation |
| [0002](0002-renamed-to-portopus.md) | Hostdeck becomes Portopus, and some identifiers stay |

## Vault and sync

| ADR | Decision |
|---|---|
| [0010](0010-key-hierarchy.md) | Vault key hierarchy |
| [0011](0011-per-field-crdt-record.md) | Record as a per-field CRDT, with a version vector |
| [0012](0012-outbox-only-with-sync-on.md) | Outbox only with sync on |
| [0013](0013-per-stream-compaction.md) | Each device compacts only its own log |
| [0014](0014-own-oauth-providers.md) | Our own clients for Google Drive, Dropbox and OneDrive |
| [0015](0015-single-object-folder.md) | Objects in a single folder |

## SSH and terminal

| ADR | Decision |
|---|---|
| [0020](0020-russh-with-ring.md) | SSH with `russh` 0.67 and `ring` |
| [0021](0021-server-key.md) | A mismatching server key is always blocked |
| [0022](0022-pool-and-reconnection.md) | One supervisor task per host |
| [0023](0023-terminal-backpressure.md) | Terminal backpressure by acknowledged bytes |
| [0024](0024-local-terminal.md) | Local terminal with `portable-pty` |
| [0025](0025-initial-folder-and-command.md) | Initial folder and command of the remote terminal |
| [0026](0026-pasting-images-in-the-terminal.md) | Images and files pasted in the terminal |
| [0027](0027-command-blocks.md) | Command blocks in the terminal |
| [0028](0028-terminal-input-editor.md) | Input editor of the terminal |
| [0029](0029-terminal-profiles-and-session.md) | Terminal profiles, last session and global shortcut |

## Files

| ADR | Decision |
|---|---|
| [0030](0030-sftp-over-raw-session.md) | SFTP over `RawSftpSession`, with names as bytes |
| [0031](0031-safe-writes.md) | Writing to a partial, atomic swap and resume |
| [0032](0032-queue-and-conflicts.md) | Queue, parallelism and conflicts |
| [0033](0033-hostile-names-and-folder-sync.md) | Hostile names and folder synchronization |
| [0034](0034-tests-and-wsl-forwarding.md) | WSL's localhost forwarding hangs under bidirectional traffic |
| [0035](0035-external-editing.md) | Editing in an external program |
| [0036](0036-ftp-and-ftps.md) | FTP and FTPS |

## Databases

| ADR | Decision |
|---|---|
| [0040](0040-session-and-connections.md) | Database session with a dedicated connection and a helper one |
| [0041](0041-suspended-pages.md) | Pages suspend the stream |
| [0042](0042-values-as-text.md) | Values in the server's text |
| [0043](0043-sql-analysis.md) | Our own lexer and conservative analysis |
| [0044](0044-read-only.md) | Read-only in two layers |
| [0045](0045-row-editing.md) | Row editing |
| [0046](0046-database-tls.md) | Database TLS through a tunnel |
| [0047](0047-csv-json-sql-files.md) | Export and import |
| [0048](0048-dump-and-restore.md) | Dump and restore with the database's tools |

## Interface

| ADR | Decision |
|---|---|
| [0050](0050-panes-in-a-flat-list.md) | Panes in a flat list |
| [0051](0051-canvas-grid.md) | Our own canvas grid |
| [0052](0052-webgl-terminal.md) | WebGL lifecycle in the terminal |
| [0053](0053-pointer-dragging.md) | Dragging with pointer events |
| [0054](0054-csp-and-frozen-prototype.md) | Strict CSP and frozen prototype |
| [0055](0055-ipc-simulator.md) | Development-only IPC simulator |
| [0056](0056-window-closing-and-updates.md) | Window and updates |
| [0057](0057-automatic-updates-and-releases.md) | Automatic updates and releases |
| [0058](0058-restarting-on-macos.md) | Restarting after an update on macOS |

## Import

| ADR | Decision |
|---|---|
| [0060](0060-importing-from-other-programs.md) | Importing from WinSCP and DBeaver |
| [0061](0061-terminal-command-history.md) | Terminal command history |
| [0062](0062-database-groups.md) | Groups for databases |
| [0063](0063-more-database-engines.md) | SQL Server, Oracle, ClickHouse, MongoDB and Redis |
| [0064](0064-order-by-hand.md) | Order by hand in the sidebar |

## Credentials

| ADR | Decision |
|---|---|
| [0080](0080-credentials.md) | Credentials as records of their own |
| [0081](0081-secrets-in-a-shell.md) | Secrets in a shell |
| [0082](0082-importing-credentials.md) | Importing credentials |

## Notes

| ADR | Decision |
|---|---|
| [0070](0070-notes-in-the-vault.md) | Notes as encrypted records, with the index in memory |
| [0071](0071-attachments-outside-the-records.md) | Attachments outside the records |
| [0072](0072-markdown-in-the-editor-and-the-core.md) | Markdown read by the editor and by the core |
| [0073](0073-mermaid-and-katex.md) | Mermaid and KaTeX, loaded on demand |

## API client

| ADR | Decision |
|---|---|
| [0090](0090-scripts-in-a-separate-process.md) | Scripts in a separate process, with QuickJS |
| [0091](0091-http-engine.md) | Our own HTTP engine over `hyper` |
| [0092](0092-api-collections-as-records.md) | API collections as records, one per item |
| [0093](0093-isolated-window-for-html.md) | An isolated window for HTML |
| [0094](0094-collections-in-a-folder.md) | Collections in a folder |

## Observability

| ADR | Decision |
|---|---|
| [0100](0100-one-contract-for-every-source.md) | One contract for every observability source |
| [0101](0101-dashboards-and-widgets.md) | A record for each widget |
| [0102](0102-charts-with-uplot.md) | Charts drawn with uPlot |
| [0103](0103-shared-queries.md) | Queries shared in the core, refresh driven by the interface |
| [0104](0104-tools-for-agents.md) | Observability tools for AI agents, without a server |

## Containers

| ADR | Decision |
|---|---|
| [0110](0110-containers-through-the-docker-api.md) | Containers through the API of Docker |
| [0111](0111-finding-the-container-engines.md) | Finding the container engines |
| [0112](0112-cleaning-what-is-not-used.md) | Cleaning what is not used, item by item |

## Remote access

| ADR | Decision |
|---|---|
| [0120](0120-x11-forwarding.md) | X11 forwarding with a fake cookie |
| [0121](0121-telnet-and-serial.md) | Telnet and serial terminals |
| [0122](0122-remote-desktops.md) | Remote desktops decoded in the core |
| [0123](0123-vnc.md) | Our own VNC client |
| [0124](0124-rdp.md) | RDP with IronRDP |

## Accounts of other tools

| ADR | Decision |
|---|---|
| [0125](0125-one-http-client-for-accounts.md) | One HTTP client for the accounts of other tools |
| [0126](0126-system-notifications.md) | System notifications |

## Git services

| ADR | Decision |
|---|---|
| [0130](0130-one-contract-for-the-git-services.md) | One contract for the git services |
| [0131](0131-tokens-of-the-git-accounts.md) | Personal tokens, replaced only on request |
| [0132](0132-acting-on-a-pull.md) | An action is sent once, with the commit on the screen |
| [0133](0133-projects-issues-and-creating.md) | Projects, issues and creating pull requests |
| [0134](0134-news-of-the-git-accounts.md) | What the git accounts announce is worked out from the inbox |
| [0135](0135-gitea-by-what-each-server-has.md) | Gitea and Forgejo by what each server has |

## Boards

| ADR | Decision |
|---|---|
| [0140](0140-boards-of-other-tools.md) | One contract for the boards of other tools |
| [0141](0141-the-way-through-a-workflow.md) | Finding the way through a Jira workflow |
| [0142](0142-rich-text-of-jira.md) | Rich text of Jira as Markdown, only when nothing is lost |
| [0143](0143-boards-of-azure-devops.md) | Boards of Azure DevOps, where a move is a single change |
| [0144](0144-lists-of-a-card-change-by-difference.md) | Labels and people of a card change by difference |
| [0145](0145-files-and-people-in-a-card.md) | Files and mentions of a card go through the core |
| [0146](0146-news-of-the-boards.md) | News of the boards by comparing two readings |
| [0147](0147-boards-for-the-agents.md) | The AI agents work in one saved board at a time |

## AI agents

| ADR | Decision |
|---|---|
| [0150](0150-mcp-server-in-the-app.md) | An MCP server inside the app |
| [0151](0151-permissions-of-the-agents.md) | Permissions of the AI agents |

## Android

| ADR | Decision |
|---|---|
| [0160](0160-android.md) | Android app |

## Adding one

Write a record when a choice is hard to reverse, surprises whoever reads the code, or rules out an obvious alternative. A
choice that a code comment explains does not need one.

1. Create `NNNN-short-title.md` with the next free number of its area. The areas go in tens, as above; a new area takes the
   next ten.
2. Keep it short, in this format:

   ```
   # NNNN: Title

   **Context.** The problem and the constraints.

   **Decision.** What was chosen, and why not the alternatives.

   **Consequences.** What changes, including the costs.
   ```

3. Add it to the table above, in the same pull request as the code.

Do not rewrite a past decision. When one changes, write a new record and add a line to the old one pointing to it.

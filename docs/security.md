# Security model

This describes what the code does today, including what it does not protect. To report a vulnerability, see
[SECURITY.md](../SECURITY.md). No independent security audit is on record.

## What is trusted

| Part | Trust |
|---|---|
| The operating system and the user's account | Trusted. Malware running as the user is out of reach |
| The Rust core | Trusted. Holds the keys and opens every connection |
| The WebView | Runs only bundled code. Gets a saved secret only on an explicit request, but it can make that request |
| SSH, FTP and database servers | Not trusted with anything beyond their own session. Names, listings and output are hostile input |
| API collections, specifications and responses | Not trusted. Scripts only run after the user allows them, in another process |
| The sync storage | Not trusted with content. Sees sizes, counts and times |
| Other synced devices | Fully trusted. Whoever has the sync key can read and change everything that syncs |

## Vault and local data

- The master password goes through Argon2id (64 MiB, 3 passes, 4 lanes) and only encrypts other keys. A random 256-bit data
  key encrypts the records, so changing the password does not rewrite them.
- Records use XChaCha20-Poly1305 with a random nonce each time and the record's kind and id as authenticated data.
- The recovery kit is a second way to open the data key. It is shown once, when the vault is created. Using it sets a new
  password and replaces the kit. **Without the password, the kit or keychain unlocking, the data cannot be recovered.**
- Unlocking through the system keychain is optional: the keychain keeps a random key that opens the data key.
- The vault locks after 15 minutes without activity by default; time suspended counts. The value is configurable, and 0 turns
  it off.
- Query history is encrypted, limited to the last 5,000 items and never synced.
- Terminal command history follows the same rules and can be turned off. It reads what the shell shows, so a password that is
  not echoed is never recorded ([ADR 0061](decisions/0061-terminal-command-history.md)).
- The open tabs, with their folders and unsaved queries, are encrypted and never synced.
- What a program prints cannot pass for a command or a folder of a local shell: the marks carry a random value
  ([ADR 0027](decisions/0027-command-blocks.md)). Paths in the output are only opened after a Ctrl+click, and network paths are
  refused.

- Notes are encrypted records. The content of the attachments is encrypted in chunks of 1 MiB, whose order and end are
  authenticated. The local versions of a note are encrypted too and never leave the device. Any text replaced other than by
  typing, such as by a restore or a backup, goes to them.
- Deleting a note permanently erases its text and its versions; other devices do the same on syncing. The sync
  storage keeps the encrypted text until the device that sent it compacts its log. A text that lost to a
  concurrent edit stays, encrypted, in the list of conflicts until it is restored or dismissed.

The database file, `hostdeck.db`, does not expose names, addresses or credentials. It does show record kinds and random ids,
device ids, clock values and how many records there are. For notes, it also shows the size of each attachment and the date and
size of each version.

Details: [ADR 0010](decisions/0010-key-hierarchy.md).

## Secrets

- Passwords, keys and passphrases are separate records. A host or a database only refers to them by id.
- In Rust they use the `Secret` type, which is wiped from memory when dropped, prints as `***` and cannot be serialized.
- A credential keeps its name, user, address, tags and notes as ordinary fields: encrypted on disk, but shown and searched in the
  interface. Only its values are secrets. See [ADR 0080](decisions/0080-credentials.md).
- One-time codes are computed in the core; the interface gets the code, not the key.
- A secret pasted into a terminal or used in a snippet goes from the core to the session, quoted for the shell. A command that
  contains a saved secret is not kept in the history. See [ADR 0081](decisions/0081-secrets-in-a-shell.md).
- `secret_reveal` is the only command that returns a saved secret, and the UI calls it when the user clicks to show it. The
  recovery kit is returned once, because it is not stored. The generic entity commands refuse secrets, accepted server keys
  and the sync configuration.
- `secret_copy` copies without passing through the WebView, asks the system to leave the value out of the clipboard history
  and clears it after 30 seconds by default, and on exit, if it is still there.
- Error messages and logs are written without secrets. Logs go only to stderr, at `warn` level unless `PORTOPUS_LOG` says
  otherwise; `russh` stays at `warn` because its debug output includes signature data.
- Dump and restore never put a password in the arguments of a process ([ADR 0048](decisions/0048-dump-and-restore.md)).

## Connections

- **SSH host keys.** An unknown key has to be accepted by the user, who sees its fingerprint. A key that does not match the
  saved one is always blocked, even if it uses another algorithm, and on every jump. The user has to forget the old key before
  accepting another. Accepted keys stay on the device and are refused if they arrive through sync. SHA-1 signatures are not
  accepted. See [ADR 0021](decisions/0021-server-key.md).
- **FTPS.** The certificate is checked before the password is sent. One issued by a public authority for that address is
  accepted; any other has to be approved by its fingerprint, and a change to it blocks the connection. FTPS never falls back
  to FTP. Unencrypted FTP exists, with a warning.
- **RDP.** The certificate follows the rules of FTPS and is checked before the login. Without TLS, the connection is refused.
- **VNC and Telnet** have no encryption, and the interface warns. Through an SSH host, the path up to it is protected by SSH.
- **X11** is off by default. While a terminal of a host with it is open, **that host can read the keys and the screen of the other
  X programs of this computer**. The host never sees the real cookie of the display ([ADR 0120](decisions/0120-x11-forwarding.md)).
- **Databases.** TLS has the modes disabled, preferred (default), required, verify CA and verify full. **Only the last two
  verify the server**, and preferred may continue without encryption. Through an SSH tunnel, the path up to the SSH server
  is protected by SSH.
- **Files.** Names coming from a server are validated before they touch the local disk
  ([ADR 0033](decisions/0033-hostile-names-and-folder-sync.md)). Remote files open in a text editor, never in the program
  associated with the extension.

## API client

- **Certificates** are always verified. One that fails can only be approved by its fingerprint, for that address; a collection
  cannot turn the check off.
- **Redirects** to another origin lose authentication, cookies and any header with a known secret.
- **Scripts** of an imported collection run only after the user allows them, once per collection and again if they change from
  outside the app. They run in a separate process without access to files, network or the vault, with limits of time, memory and
  output. It is not a sandbox of the operating system ([ADR 0090](decisions/0090-scripts-in-a-separate-process.md)).
- **An allowed script can read the variables of its collection and send them anywhere.** That is how Postman scripts work. The
  console shows every request a script makes.
- **Local files** are only sent if the user chose them in a dialog. An import, a pasted cURL command, a script or a change in a
  linked folder cannot name one.
- **HTML** of a response opens in a window without commands, network or navigation
  ([ADR 0093](decisions/0093-isolated-window-for-html.md)).
- **History** of requests and responses is encrypted, limited, never synced and can be turned off. Authentication, cookies and
  secret variables are masked. **What the server answers is not**, so a token in the body of a response is kept.
- **Linked folders** never get the value of a secret, and paths and links cannot lead out of them
  ([ADR 0094](decisions/0094-collections-in-a-folder.md)).
- **Exports** leave the secrets out unless the user asks for them.
- Production is only marked. **Sending a request to production asks for no confirmation**, whatever the method.

## Protection against mistakes

- `UPDATE` and `DELETE` without an effective `WHERE`, `DROP` and `TRUNCATE` require typing a confirmation, on every
  connection. In production, so does a statement the analyser does not understand. The core checks it, not only the UI.
- A database is production if it, or the SSH host it goes through, is marked as such. Restoring a dump into production requires
  typing the connection's name.
- Read-only connections are enforced twice: only known read statements are sent, and the database session is opened in read
  mode. See [ADR 0044](decisions/0044-read-only.md).
- Other confirmations, such as running a snippet on production hosts, deleting files, importing CSV or applying row edits, are
  only in the interface.

These protect against accidents, not against someone with the credentials. Use a database account with limited privileges
for that.

## Sync and backup

- Off by default. Everything is encrypted before leaving the device; the provider never gets a name, address or credential.
  The object name is authenticated, so one object cannot be passed off as another.
- Attachments of notes are sent encrypted, without name or type. The provider can see how many there are and their approximate
  size. A deleted one stays in the storage, encrypted, for at least 30 days.
- Passwords and keys only sync if the user turns that on, per device.
- Removing a device does not take back what it downloaded, nor its key. Rotate the key after removing one you do not trust.
- The backup file has its own password and **always includes passwords and private keys**, encrypted, and the notes with their
  attachments. A file that was cut, reordered or changed is refused before anything is restored.
- OAuth uses PKCE in the system browser. Tokens are kept encrypted in the local database.

The format and what the provider can learn are in [sync-protocol.md](sync-protocol.md).

## Observability sources

- Sources are only read. Commands on hosts are fixed, without `sudo`, and database widgets use a session that is always
  read-only. In Grafana and New Relic the token may allow more than that: create one with the least privilege.
- Requests leave from the core, only to the origin of the source, and redirects are not followed. The interface never receives a
  saved token.
- A token is not sent over plain HTTP, unless through an SSH host, to this computer, or if the user accepts it for that source.
- Google Cloud, Azure and AWS use the login of their CLI. Those credentials stay in memory and are not saved.
- Logs, errors and labels may have been written by anyone: they are shown as text, never as HTML. They stay in memory only.
- An imported dashboard has no source, and its queries are shown and only run after the user agrees.

## Boards

- The token stays in the vault and goes only to the address of its account. In Jira and Azure DevOps it may allow more than the boards
  need: create it with the least scope and an end date.
- Cards, comments and files are read when shown and are not saved on the disk. A file is only written where the user chooses, with a
  name cleaned of folders, and pictures are shown only when asked for.
- What is written in a card came from other people: it is shown without HTML, and a title only appears in a notification of the
  system if the user wants it.
- What the user does appears in the tool in their name, for the whole team. The label of a blocked card in Trello and Azure DevOps too.
- The branch of a card is created with the git of this computer, without a shell, and never over changes that were not committed.

## AI agents

- The MCP server is off until the user starts it, and only listens on 127.0.0.1. Every request needs a token, and those with the
  `Host` or `Origin` of a web page are refused.
- Agents only reach what was chosen on the page, and nothing is chosen at first. A change waits for the user in the window, by
  default always ([ADR 0151](decisions/0151-permissions-of-the-agents.md)).
- **What an agent reads leaves this computer**, for the provider of its model: files, rows, notes, cards and the values of the keys that
  were allowed. Shapes of secrets are masked in what comes from the observability sources and in the log, as best effort; files,
  notes and query results are not masked.
- A text the agent reads may try to give it orders. Read each request before allowing it, above all "Always allow".
- Boards are allowed one by one, although the token of the account reaches others
  ([ADR 0147](decisions/0147-boards-for-the-agents.md)). There is no tool to delete a card.
- With writing on a host, a command can do whatever the account of that host can.
- `mcp.json`, in the data folder, has a token that changes at each start and is removed when the server stops. A process
  running as the user can read it and act as an agent, within the same permissions.
- When the vault locks, what agents were doing stops and their sessions close.

## The app itself

- The CSP allows only bundled scripts, no `eval`, no remote content and no connections other than Tauri's IPC. Inline styles
  are allowed because the terminal and the editor need them ([ADR 0054](decisions/0054-csp-and-frozen-prototype.md)).
- The window's permissions are listed one by one in `src-tauri/capabilities/`.
- There is no telemetry and no crash reporting. The app connects to the servers the user opens, to the sync provider if there
  is one, to the observability sources and the git services the user adds, to the addresses of the API requests the user sends, and to GitHub to look for a new version when it opens and once a day. A preference turns that off.
- Updates are verified with the public key embedded in the build ([release.md](release.md)).
- Cryptography comes from established crates (`argon2`, `chacha20poly1305`, `rustls` with `ring`, `russh`). `unsafe` is denied
  in the workspace.

## On Android

- The key for opening with a fingerprint or a face is encrypted by the Android Keystore, which asks for one of them at every use.
  Enrolling another discards it.
- The vault stays out of the backups of the system, and from Android 13 on the list of recent apps does not show the
  screen.
- The "Portopus folder" of the file panes can be read through a cable and by whoever has access to the files of the device. Nothing of
  the vault goes there. Files being opened or saved pass through the cache of the app, which is emptied when it starts.
- The APK is signed by a key of the project. The app tells about new versions, but the user downloads and installs them.

## Limitations

- **An unlocked vault is open.** A process running as the user can read the app's memory or drive its interface. With
  keychain unlocking on, the vault is only as safe as the system session.
- **Locking does not disconnect.** It wipes the data key and hides the interface. Open terminals, database sessions, tunnels
  and transfers go on, and their credentials may still be in memory for reconnecting.
- **A secret in a shell is out of the vault.** It may stay on the screen, in the shell's own history and, while a command runs, in
  the server's process list. Very short values and plain lower-case words are not recognised by the command history.
- **A password and its one-time code in the same vault are a single factor** for whoever opens the vault.
- **Secrets typed in the wrong place stay in the open.** A token written in an address, a body or an ordinary variable of a request is
  saved, exported and written to a linked folder as it is. The import points out the ones it recognises.
- **Memory wiping is partial.** What is typed or revealed also exists as JavaScript strings, which cannot be wiped, and
  libraries may keep copies. Mermaid, for one, may keep the last diagram of a note until the app closes.
- **An old password still opens an old copy.** The data key does not change with the password, so someone with an old copy of
  the database and the old password can read it, and newer copies too.
- **The sync provider can try to guess the password.** The repository metadata contains a key encrypted with the master
  password. Argon2id makes each attempt expensive, but a weak password can fall. The interface asks for at least 10
  characters and does not measure strength.
- **The provider can withhold data.** It can delete or hide objects, and omitting the newest ones is not detectable.
- **Joined devices are trusted.** One of them can change a host's address, or the startup command of a host or a
  terminal profile, for the others.
- **Files outside the vault are not encrypted**: exports, including those of a password manager after importing them, dumps, downloads and remote files open in an external editor. The
  latter sit in `external-edit` in the data folder until the app closes, or longer if a change could not be uploaded.
- **The recovery kit, when copied, is not cleared from the clipboard.** Only secrets copied from the vault are.
- **Tunnels have no authentication of their own.** Any process on the computer can use an open tunnel's local port,
  including the one opened for a database, though it still needs that service's credentials. A tunnel bound to `*` is open
  to the network.
- **Access to Docker is access to the machine.** Whoever can use the service can usually become administrator of the computer or
  host. The app uses the access the user already has and never exposes the API. Names of environment variables are shown and
  their values only on request, but logs are shown as they are.
- **SQL analysis does not see everything**, such as changes made inside a function or procedure.
- **RSA.** The `rsa` crate used for RSA keys has a known advisory about timing, RUSTSEC-2023-0071
  ([ADR 0020](decisions/0020-russh-with-ring.md)). Prefer Ed25519.

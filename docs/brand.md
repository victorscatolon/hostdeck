# Portopus brand

The source for the name, the voice and the look of Portopus. It has everything needed to write and build
[portopus.dev](https://portopus.dev). What the app does is in the [README](../README.md); the interface of the app itself is in
[design.md](design.md).

## Name

**Portopus** joins *port* and *octopus*: one app with an arm for each thing you do on a server.

- Say it as "PORT-oh-pus", like *octopus*.
- In text it is always **Portopus**, with a capital P. The logo is lower case, and only the logo.
- Commands, packages and addresses are lower case: `portopus`, `portopus.dev`.
- It is never "PortOpus", "Port-o-pus" or "the Portopus".
- Until version 0.4.0 it was called Hostdeck. Say so only where someone may be looking for the old name: release notes, the
  first weeks of the site, the FAQ.

## In short

| | English | Português |
|---|---|---|
| **Tagline** | All your servers, within arm's reach. | Todos os seus servidores ao alcance de um braço. |
| **One sentence** | Portopus is a free, open-source desktop app that puts the terminal, files, databases and everything else on your servers in one place. | O Portopus é um app de desktop gratuito e de código aberto que reúne terminal, arquivos, bancos de dados e tudo o mais dos seus servidores em um só lugar. |
| **The idea** | Save the server once. Open everything from it. | Salve o servidor uma vez. Abra tudo a partir dele. |

Spare lines, for posts and section titles:

- One octopus. Every port.
- Fewer windows. More arms.
- Your SSH client grew arms.

## Who it is for

Developers and small teams who look after their own servers. Today they keep an SSH client, an SFTP client, a database client, an
API client and a password manager open, and type the same address in each of them.

**What makes it different:** everything starts from the **host**. The connection saved for the terminal also opens the files, the
containers and a database that only the server can reach, through an SSH tunnel, with nothing to set up again.

## Voice

A capable colleague with a sense of humour: explains quickly, does not show off, and is serious about your data.

| Do | Do not |
|---|---|
| Say what happens: "Opens the database through the server" | "Seamlessly empowers your workflow" |
| Short sentences, in the active voice, to "you" | Jargon to impress, exclamation marks in a row |
| One octopus joke per page, at most | Puns in errors, security, prices or data loss |
| Admit what is missing | Promise what was not tested |

Do not use "blazingly fast", "next-generation", "revolutionary", "AI-powered" or "military-grade". Name the algorithm instead.

## Logo

| File | Use |
|---|---|
| [`portopus-logo-light.svg`](brand/portopus-logo-light.svg) | Symbol and name, on light backgrounds |
| [`portopus-logo-dark.svg`](brand/portopus-logo-dark.svg) | Symbol and name, on dark backgrounds |
| [`portopus-symbol.svg`](brand/portopus-symbol.svg) | The octopus alone, on any background of the palette except coral |
| [`portopus-icon.svg`](brand/portopus-icon.svg) | App icon and social profiles |
| [`portopus-favicon.svg`](brand/portopus-favicon.svg) | Icon at 48 px or less: larger octopus, thicker face, no dots |

- **The face is a terminal prompt**, `>_`. It always faces the same way: never mirror or rotate it.
- **Each arm ends in a port.** Only one is lit, in mint: the connection in use.
- Free space around the logo: at least the width of one arm. Minimum width: 96 px for the logo, 16 px for the favicon.
- Do not change the colours, add an outline, shadow or gradient, stretch it, or write the name in another typeface.
- It is not the GitHub Octocat nor the Octopus Deploy logo. Do not add suckers, a cat face or a full circle behind it.

## Colour

| Name | Value | Use |
|---|---|---|
| **Coral** | `#ff6f4f` | The octopus, main button, highlights |
| **Deep coral** | `#c2391b` | Links and coral text on a light background |
| **Ink** | `#17212b` | Text on light, dark backgrounds, text on coral |
| **Mint** | `#7df0cf` | A live connection, small details on ink. Never on a light background |
| **Paper** | `#f4f6f5` | Light background, text on ink |

Contrast (WCAG AA asks for 4.5:1 in text):

| Pair | Ratio | Text |
|---|---|---|
| Ink on paper | 15.0:1 | yes |
| Mint on ink | 11.8:1 | yes |
| Coral on ink, ink on coral | 5.9:1 | yes |
| Deep coral on paper | 5.0:1 | yes |
| White on coral | 2.8:1 | **no** |
| Coral on paper | 2.5:1 | **no**, only for shapes |

So a coral button has **ink** text, never white. Coral covers about a tenth of a page; ink and paper do the rest.

These are the colours of the brand. The app keeps its own palette, where teal is the accent and red and amber have a meaning:
coral does not go into its interface.

## Type

| Typeface | Use |
|---|---|
| **Fredoka** SemiBold (600) | The name in the logo, and large titles of the site |
| **IBM Plex Sans** 400 and 600 | Text, buttons and menus. The same as in the app |
| **JetBrains Mono** 400 | Commands, addresses and code. The same as in the app |

All three have the SIL Open Font License. Serve them from the site itself, not from a third party. In the logo the letters are
already outlines.

## Images

- **Show the app.** The real screenshots in [`screenshots/`](screenshots) come before any illustration.
  [`tour.gif`](screenshots/tour.gif) goes through every module.
- **The octopus is flat**: solid shapes, round ends, no texture, no 3D. It can hold things, one per arm.
- **Movement:** an arm reaches a server and its port lights up in mint. Short, once, and off with `prefers-reduced-motion`.
- No photos of data centres, glowing globes, padlocks or hooded people.

## The site

One page, in English and Brazilian Portuguese, with light and dark themes. Its job is a download.

| # | Section | Content |
|---|---|---|
| 1 | **Opening** | Tagline, the one sentence, download button for the visitor's system, link to GitHub, the tour |
| 2 | **The idea** | Save the server once, open everything from it. One host at the centre, one arm per module |
| 3 | **Modules** | The list below, each with its screenshot |
| 4 | **Security** | The facts below, with a link to [security.md](security.md) |
| 5 | **Moving in** | What it imports |
| 6 | **Download** | The three systems, and the warning about certificates |
| 7 | **Questions** | The answers below |
| 8 | **Footer** | GitHub, changelog, licence, security reports |

### Modules

| Module | Title | Text | Screenshot |
|---|---|---|---|
| Terminal | A terminal that remembers | Tabs, panes, command blocks, tunnels, jump hosts, and snippets on several hosts at once. | `terminal-split.png` |
| Files | Files, side by side | SFTP and FTP in two panes, with a queue that pauses and resumes, and a warning if the file changed on the server. | `files-dark.png` |
| Databases | The database behind the server | MySQL/MariaDB, PostgreSQL, SQLite, SQL Server, Oracle, ClickHouse, MongoDB and Redis, through an SSH tunnel if needed. | `database-dark.png` |
| APIs | Requests from where they matter | HTTP, WebSocket and gRPC. Opens Postman, OpenAPI, Insomnia and Bruno files, and can send from inside a host. | `api-dark.png` |
| Dashboards | From the error to the server | Grafana, Prometheus, clouds, hosts and databases on one screen. | `dashboard-dark.png` |
| Containers | Docker and Podman, local or not | Start, stop, logs, terminal and usage, on this computer, in WSL and on the hosts. | `containers.png` |
| Remote access | Screens too | VNC and RDP in a tab, X11 windows, Telnet and serial. | `remote-desktop-form.png` |
| Notes | Runbooks that run | Markdown compatible with Obsidian vaults. Shell and SQL blocks run on your hosts and databases. | `notes-dark.png` |
| Keys | Keys by project | Tokens, API keys and passwords, with one-time codes and a generator. | `keys-dark.png` |

### Security

- Data is encrypted on the computer with a master password: Argon2id and XChaCha20-Poly1305.
- It works offline and without an account.
- Sync is optional and end-to-end encrypted, to a place you choose: a folder, S3, WebDAV, SFTP, Google Drive, Dropbox or
  OneDrive.
- A server whose key changed is blocked.
- Destructive database commands ask you to type a confirmation.

### Moving in

`~/.ssh/config`, WinSCP and DBeaver, with passwords and tunnels. Keys from `.env`, Bitwarden and 1Password. Collections from Postman,
Insomnia and Bruno. Obsidian vaults.

### Questions

- **Is it free?** Yes. It is open source, under the MIT license.
- **Which systems?** Windows 10 or later (x64), macOS (Apple Silicon and Intel) and Linux (x64).
- **Why does the system warn me when I install it?** The installers do not have a Windows or Apple certificate yet. The README
  says how to continue.
- **Where is my data?** On your computer, encrypted. Nowhere else unless you turn sync on.
- **What if I forget the master password?** The recovery kit opens the vault. Without either, nobody can.
- **Is this Hostdeck?** Yes, with a new name. Your vault opens as before.

### What not to claim

- It is in its early versions: do not write "production-ready" or show numbers of users, or testimonials that do not exist.
- Google Drive, Dropbox, OneDrive, New Relic, SigNoz, Google Cloud, Azure and AWS were not tested with real accounts.
- Do not imply that the companies named here support the project. Their logos only show compatibility.
- The Android app is new and is only published on GitHub, not in a store. There is no version for iOS, no team plan and no hosted
  service.

### Search and sharing

| | |
|---|---|
| **Title** | Portopus: SSH, files and databases in one desktop app |
| **Description** | Free, open-source desktop app for your servers: terminal, SFTP, databases, APIs, containers and notes. Encrypted, offline, for Windows, macOS and Linux. |
| **Sharing image** | 1200×630, ink background, dark logo, tagline, and a screenshot cut by the edge |
| **Favicon** | `portopus-favicon.svg`, with a 180 px PNG of `portopus-icon.svg` for Apple devices |

## Links

| | |
|---|---|
| Site | <https://portopus.dev> |
| Code | <https://github.com/victorscatolon/portopus> |
| Download | <https://github.com/victorscatolon/portopus/releases/latest> |
| Security reports | <https://github.com/victorscatolon/portopus/security/advisories/new> |

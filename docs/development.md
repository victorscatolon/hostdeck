# Development

How to build, run and test Portopus, and the conventions of the code. Branches, commits and pull requests are in
[CONTRIBUTING.md](../CONTRIBUTING.md); the structure of the code is in [architecture.md](architecture.md).

## Setup

- Stable Rust, with `clippy` and `rustfmt`.
- Node 22 or later (CI uses 24) and pnpm 10.
- The [Tauri prerequisites](https://tauri.app/start/prerequisites/) for your system. On Ubuntu, CI installs
  `libwebkit2gtk-4.1-dev librsvg2-dev libayatana-appindicator3-dev libdbus-1-dev`.
- For the APK: JDK 17, the Android SDK with an NDK (r28 or later), `libclang` and
  `rustup target add aarch64-linux-android x86_64-linux-android`.
- Docker with Compose, only for the integration tests.

```
pnpm install
pnpm build       # creates dist/, which the app crate needs to compile
pnpm tauri dev
```

## Commands

| Command | Use |
|---|---|
| `pnpm tauri dev` | The full app, with reload |
| `pnpm dev:mock` | Only the interface, in a browser, with simulated data |
| `pnpm tauri build` | Installers for the current system |
| `pnpm android --debug` | APK for a phone, in `target/android/`. `--target x86_64` builds for the emulator |
| `pnpm typecheck`, `pnpm lint`, `pnpm test` | Types, ESLint and the frontend unit tests |
| `pnpm build` | Production bundle of the frontend, in `dist/` |
| `pnpm check:bundle` | Checks that `dist/` has no simulator, `eval` or remote resource, and shows its size |
| `pnpm notices` | Collects the third-party licences the app shows; `pnpm tauri build` runs it |
| `cargo test --workspace` | Rust tests that need no service |
| `cargo clippy --workspace --all-targets -- -D warnings` | Lints |
| `cargo fmt --all` | Formatting |

Use `-p portopus-<crate>` to work on one crate.

| Variable | Effect on the app |
|---|---|
| `PORTOPUS_DATA_DIR` | Uses another data folder. Set it to keep development apart from your own vault |
| `PORTOPUS_LOG` | Log filter for stderr, such as `info` or `portopus_ssh=debug` (default: `warn`) |

The app allows a single instance: close the installed one before running yours.

## Android

`pnpm android` finds the SDK in `ANDROID_HOME` or in its usual folder and uses the newest NDK there, unless `NDK_HOME` says otherwise.
On Windows, set `LIBCLANG_PATH` to the folder of `libclang.dll`: the package `libclang` of PyPI has one.

```
pnpm android --debug --target x86_64
adb install -r target/android/*.apk
```

Without `src-tauri/gen/android/keystore.properties`, the APK gets the test key of the computer and does not install over a published
one. The page of a debug build can be inspected at `chrome://inspect`. CI attaches an APK for phones to each pull request.

## Integration tests

They run against real servers in containers:

```
docker compose -f docker/compose.yml up -d --build
cargo test -p portopus-ssh -p portopus-desktop -p portopus-transfer -p portopus-db -p portopus-sync -p portopus-api -p portopus-observe -p portopus-containers -p portopus-forge -p portopus -- --ignored
docker compose -f docker/compose.yml down
```

They live in `crates/<crate>/tests/`, marked with `#[ignore = "requires docker/compose.yml"]`. Each one creates and removes its
own data under a unique name, so they can run in parallel. MySQL takes a while to accept connections the first time.

`cargo test --workspace -- --ignored` also runs two tests that use the real system keychain.

All ports are on 127.0.0.1:

| Service | Port | Access |
|---|---|---|
| OpenSSH | 42022 | `deck` / `deck-test`, or the key `docker/sshd/id_test`; internal host `ssh-inner:22` through a jump |
| vsftpd | 42121 (FTP and FTPS), 42990 (implicit FTPS) | `deck` / `deck-test`; `LIST` only; data on 42130–42169 |
| ProFTPD | 42221 (FTP and FTPS) | `deck` / `deck-test`; `MLSD` and `MFMT`; data on 42170–42189 |
| Telnet | 42023 | `deck` / `deck-test` |
| TigerVNC | 45900 | password `deck-test` |
| xrdp | 43389 | `deck` / `deck-test`; TLS, without NLA |
| MySQL 8.4 | 43306 | `deck` / `deck-test` (root: `portopus-test`), database `portopus`; `mysql:3306` from inside SSH |
| PostgreSQL 17 | 45432 | `deck` / `deck-test`, database `portopus`; `postgres:5432` from inside SSH |
| ClickHouse | 48123 (HTTP) | `deck` / `deck-test`, database `portopus` |
| MongoDB 8 | 47017 | `deck` / `deck-test`, database `portopus` |
| Redis 8 | 46379 | password `deck-test` |
| SQL Server 2022 | 41433 | `sa` / `Deck-test-2026` |
| Oracle 23ai Free | 41521 | `system` / `deck-test`, service `FREEPDB1` |
| MinIO | 49000 | `portopus` / `portopus-test` |
| Prometheus | 49090 | none; one alert always fires |
| Alertmanager | 49093 | none |
| Loki | 43100 | none; the tests send the logs |
| Grafana | 43000 | `admin` / `portopus-test`; the test creates a Viewer token |
| Gitea 1.26 | 43080 | `deck` / `deck-test`, administrator; the tests create the people, the tokens and the projects |
| Forgejo 11 | 43081 | the same |
| WebDAV | 48080 | `deck` / `deck-test` |
| Podman 5.8 | none | `docker exec` into the service, which runs containers of its own; the tests also use the Docker that runs Compose, on Windows the one in WSL |

SQL Server and Oracle need about 4 GB of memory, so they only start with `--profile heavy`, or by name:
`docker compose -f docker/compose.yml up -d sqlserver oracle`. Their tests fail without them.

These credentials and the key only serve the local test containers.

| Variable | Effect on the tests |
|---|---|
| `PORTOPUS_SSH_PORT` | Port where Compose publishes SSH |
| `PORTOPUS_TEST_SSH_PORT` | SSH port, in `portopus-db` and the end-to-end tests |
| `PORTOPUS_TEST_SSH` | SSH `address:port`, in `portopus-transfer` and `portopus-api` |
| `PORTOPUS_TEST_FTP` | FTP address, in `portopus-transfer`, with the same ports |
| `PORTOPUS_TEST_WSL` | Distribution with Docker, in `portopus-containers` on Windows (default: `Ubuntu-24.04`) |
| `PORTOPUS_GITEA_IMAGE` | Image of the `gitea` service in Compose, such as `gitea/gitea:1.21.11-rootless`, the oldest that works |
| `PORTOPUS_TEST_GITEA` | Address of the only server that `portopus-forge` tries, instead of those two |
| `PORTOPUS_SEEDS` | Number of simulations in the sync convergence test (default: 40), which needs no Docker |

- The dump test also uses `mysqldump`, `mysql`, `pg_dump` and `psql` from the computer, if installed. `pg_dump` cannot be older
  than the server.
- Some database TLS checks need a server and certificate that are not in Compose. They only run with `PORTOPUS_TEST_PG_TLS_CA`
  or `PORTOPUS_TEST_MYSQL_CA`, which CI does not set.
- On Windows with Docker inside WSL, the SSH port may hang under heavy traffic: see
  [ADR 0034](decisions/0034-tests-and-wsl-forwarding.md).

## The interface without the core

`dev/` has a simulator that answers the IPC commands in the browser with sample data. The app's code does not know it exists,
and it never goes into the bundle. It follows the types of the contract, not the real behaviour, so it does not replace testing
the app. See [ADR 0055](decisions/0055-ipc-simulator.md).

`pnpm dev:mock` serves it at `http://127.0.0.1:1421`. Parameters in the address:

| Parameter | Effect |
|---|---|
| `theme=light`, `locale=pt-BR` | Initial preferences; `theme` also takes the ids in `src/lib/app-themes.ts` |
| `state=missing`, `state=locked` | Vault not created, or locked |
| `empty` | No saved data |
| `transfers` | Transfers in the queue |
| `nogpu` | Terminal without WebGL |
| `update` | A new version is available |
| `containers=none`, `containers=stopped`, `containers=denied` | No Docker or Podman, or the one of this computer stopped or without access; `containers=many` has 200 containers |

With it running, in another terminal:

- `pnpm smoke [filter]` runs complete flows in a real browser: focus, canvas, dragging, closing sessions.
- `pnpm shots [filter]` regenerates `docs/screenshots/`. Run it when a change affects those screens.
- `pnpm tour` records `docs/screenshots/tour.gif`, the animation of the README. It needs `ffmpeg`.

They use the installed Chrome; `BROWSER=msedge` picks Edge. `pnpm measure` measures the grid and the terminal, on a build
served with the production CSP:

```
pnpm exec vite build --config dev/vite.config.ts
node dev/serve-csp.mjs
pnpm measure
```

## End to end

`dev/e2e.mjs` drives the real app, with the Compose services running. It only works on Windows, because it controls WebView2
through a debugging port that the normal build does not open:

```
pnpm tauri build --no-bundle --config dev/e2e.conf.json
node dev/e2e.mjs target/release/portopus.exe          # everything
node dev/e2e.mjs target/release/portopus.exe ^local   # only the local terminals, without the services
```

It uses a disposable data folder. `KEEP=1` leaves the app open at the end and `TRACE=file.json` records the grid scrolling, to
open in Perfetto. CI does not run it. Never distribute that build.

`dev/e2e-observe.mjs` does the same for the dashboards, with the same executable: a Prometheus reached only through SSH, Grafana
with a Viewer token, Loki, a real database, the palette, exporting and locking. It needs `ssh`, `postgres`, `prometheus`,
`grafana`, `loki` and `alertmanager` running.

`dev/e2e-containers.mjs` does the same for the containers, also with that executable. It uses the Docker of a WSL distribution and
an SSH host it creates there, with Docker and Podman inside, and acts only on what it creates.

`dev/e2e-mcp.mjs` does the same for the AI agents, also with that executable and the services `ssh`, `postgres` and `prometheus`. An
agent of its own connects through `portopus --mcp`.

`dev/e2e-notes.mjs` does the same for the notes and needs no service. It imports a small vault that it creates, edits, locks,
syncs two devices through a folder and restores a backup:

```
pnpm tauri build --no-bundle --config dev/e2e-notes.conf.json
node dev/e2e-notes.mjs target/release/portopus.exe
```

Its build has its own identifier, so it can run with the installed app open. `SHOTS_DIR=folder` saves a picture of each step.

`dev/e2e-api.mjs` does it for the API client, with a server of its own. Only the step that goes through a host needs the
services `ssh` and `webdav`, and is skipped without them:

```
pnpm tauri build --no-bundle --config dev/e2e-api.conf.json
node dev/e2e-api.mjs target/release/portopus.exe
```

## Libraries of the API scripts

`crates/script/js/libs` has the libraries that Postman scripts can `require`. They are generated and committed:

- `dev/script-libs` bundles them: `npm ci && npm run build` in that folder, after changing a version.
- `dev/newman-parity.mjs` runs the scripts of `crates/script/tests/parity` in Newman and records the answers that the Rust test
  expects. Newman is only needed to change those scripts.

## Conventions

**Rust**

- No `unwrap`, `expect` or `panic!` outside tests, and no `unsafe`. The workspace lints deny them.
- Errors are `portopus_core::Error`, with an `ErrorCode` the interface can translate. No secrets in messages, logs or `Debug`:
  use `Secret` for anything sensitive.
- Long operations accept a `CancellationToken`. Large data is streamed.
- TLS is always `rustls` with `ring`: no OpenSSL, no `aws-lc`. The only exception is
  the Oracle client, which compiles `aws-lc`; see [ADR 0063](decisions/0063-more-database-engines.md). SQLite is always the workspace's `sqlx`, so that there is a
  single copy of `libsqlite3`.
- A dependency used by several crates goes in `[workspace.dependencies]`; one used by a single crate goes in that crate. Enable
  only the features you need.

**TypeScript and Vue**

- `<script setup>`, strict types and no ESLint warnings.
- Text goes through `vue-i18n`, in `src/i18n/en.ts` and `src/i18n/pt-BR.ts`. A test checks that both have the same keys.
- Colours and sizes come from the tokens described in [design.md](design.md).
- Large integers and decimals from a database stay as text. Never convert them to `number`.

**Everywhere**

- Code, comments and documentation in English. Comment what the code does not show.
- No mocks in production code, no buttons without a function and no hidden `TODO`: say what is missing in the pull request.
- Decisions that are hard to reverse get a [decision record](decisions/README.md).

## Generated types

`src/ipc/bindings/` is generated from `crates/core` when its tests run. After changing a type that crosses the IPC, run
`cargo test -p portopus-core` and commit the result: CI fails if the files are out of date.

## Database migrations

Local migrations are in `crates/store/migrations`. `sqlx` stores a checksum of each applied file and refuses to open a database
whose migration changed, even in a comment. So **never edit a migration that was already applied**: add a new one, such as
`0002_description.sql`. That is also why the comments in `0001_initial.sql` are still in Portuguese.

`dev/e2e-remote.mjs` does the same for remote desktops, X11 and Telnet, with the services `ssh`, `telnetd`, `vnc` and `xrdp`. With
`^speed` it only measures the screens, against a server of its own (`dev/vnc-synthetic.mjs`):

```
pnpm tauri build --no-bundle --config dev/e2e-remote.conf.json
node dev/e2e-remote.mjs target/release/portopus.exe
```

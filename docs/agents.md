# Parallel development guide

Read `PLAN.md` (requirements), `crates/core/src/*` (contracts) and `src/ipc/commands.ts` (IPC).

- Each agent changes **only its own directory**. `crates/core`, the root `Cargo.toml`, `src/ipc/commands.ts`
  and `docker/` belong to the tech lead: ask for changes in your report, or work around them inside your crate.
- New dependencies go in your crate's `Cargo.toml`, at the current stable version, with minimal features.
  TLS always `rustls` with `ring` (no OpenSSL or aws-lc). SQLite always through the workspace's `sqlx`.
- Build in a directory of your own: `CARGO_TARGET_DIR=<somewhere>/<crate>` and `CARGO_BUILD_JOBS=4`. Always use
  `-p hostdeck-<crate>`.
- No `unwrap`/`expect`/`panic` outside tests, no `TODO`, no mocks in production code, no secrets in logs, errors
  or `Debug`. `cargo clippy --all-targets -- -D warnings` and `cargo fmt` clean.
- Everything in the repository is in English. Comments only for what the code does not show.
- Do not commit. Do not touch containers, ports or files of other projects: other systems may share the same
  Docker. Never use `docker prune`, a global `docker stop` or `wsl --shutdown`.
- Slow commands: split them into independent parts and run them in parallel, without skipping any test.
- Relevant decisions: `docs/decisions/NNNN-title.md`, short (context, decision, consequence).

## Test services (`docker/compose.yml`, on 127.0.0.1)

| Service | Port | Access |
|---|---|---|
| OpenSSH | 42022 | `deck` / `deck-test`, or the key `docker/sshd/id_test`; internal host `ssh-inner:22` through a jump |
| vsftpd | 42121 (FTP and FTPS), 42990 (implicit FTPS) | `deck` / `deck-test`; `LIST` only; data on 42130–42169 |
| ProFTPD | 42221 (FTP and FTPS) | `deck` / `deck-test`; `MLSD` and `MFMT`; data on 42170–42189 |
| MySQL 8.4 | 43306 | `deck` / `deck-test` (root: `hostdeck-test`), database `hostdeck`; `mysql:3306` from inside SSH |
| PostgreSQL 17 | 45432 | `deck` / `deck-test`, database `hostdeck`; `postgres:5432` from inside SSH |
| MinIO | 49000 | `hostdeck` / `hostdeck-test` |
| WebDAV | 48080 | `deck` / `deck-test` |

These credentials and the key only serve the local test containers.

Integration tests live in `crates/<crate>/tests/`, marked with `#[ignore = "requires docker/compose.yml"]`, and run with
`cargo test -p hostdeck-<crate> -- --ignored`. Each test creates and removes its own data under a unique name.

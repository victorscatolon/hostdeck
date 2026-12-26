# Contributing

Thanks for your interest in Hostdeck. The project has a single maintainer, so for anything larger than a small fix, open an
issue first and agree on the direction before writing the code.

- Bugs and ideas: use the [issue forms](https://github.com/victorscatolon/hostdeck/issues/new/choose). Never paste passwords,
  keys or real hostnames.
- Vulnerabilities: never in a public issue or pull request. See [SECURITY.md](SECURITY.md).
- Behaviour: see the [code of conduct](CODE_OF_CONDUCT.md).

Requirements and how to run the app are in the [README](README.md#development). Code rules and the test services are in
[docs/development.md](docs/development.md), and past decisions in [docs/decisions](docs/decisions).

## Branches

The project follows gitflow.

| Branch | Starts from | Merges into | Purpose |
|---|---|---|---|
| `main` | | | released code; each release is tagged `vX.Y.Z` |
| `develop` | | | integration of the next version |
| `feature/<name>` | `develop` | `develop` | new features, documentation, maintenance |
| `bugfix/<name>` | `develop` | `develop` | fixes for the next version |
| `release/x.y.z` | `develop` | `main` and `develop` | version number, changelog and last fixes |
| `hotfix/x.y.z` | `main` | `main` and `develop` | urgent fix to a released version |

Fork the repository, create your branch from `develop` and open the pull request against `develop`. The maintainer handles
`release/*` and `hotfix/*`.

## Commits

Commits and pull request titles follow [Conventional Commits](https://www.conventionalcommits.org/en/v1.0.0/), and CI checks
both:

```
feat(ssh): reuse the connection for new tunnels
fix(transfer): keep the queue order after a retry
docs: explain the test services
```

- **Types:** `feat`, `fix`, `docs`, `test`, `ci`, `refactor`, `perf`, `chore`, `build` and `revert`.
- **Summary:** in English, imperative, lower case, no final period.
- **Breaking change:** `!` before the colon (`feat(sync)!: ...`) and a `BREAKING CHANGE:` footer saying what to do.
- **Scope:** optional, the part that changes:

| Scope | Part |
|---|---|
| `core`, `vault`, `store`, `ssh`, `transfer`, `db`, `sync`, `import`, `observe`, `containers`, `mcp` | the crate of the same name in `crates/` |
| `app` | `src-tauri` |
| `ui` | `src` |
| `dev` | `dev` and `docker`: simulator, browser tests, test services |
| `deps` | dependency updates |
| `release` | preparing a version |

## Checks before a pull request

These are the checks CI runs on every pull request:

```
pnpm install --frozen-lockfile
pnpm typecheck
pnpm lint
pnpm test
pnpm build

cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
```

Run `pnpm build` before the Rust commands: the app crate needs the `dist` folder. The Rust tests also regenerate the
TypeScript types in `src/ipc/bindings`; commit them if they changed.

If you touched `ssh`, `desktop`, `transfer`, `db`, `sync`, `observe`, `containers` or `forge`, also run the integration tests, which need Docker:

```
docker compose -f docker/compose.yml up -d --build
cargo test --locked -p hostdeck-ssh -p hostdeck-desktop -p hostdeck-transfer -p hostdeck-db -p hostdeck-sync -p hostdeck-observe -p hostdeck-containers -p hostdeck-forge -- --ignored
```

CI also runs `cargo audit`. For UI changes, two optional checks help: `pnpm check:bundle` after the build, and `pnpm smoke`
with `pnpm dev:mock` running in another terminal (it uses Chrome).

## Pull requests

- One subject per pull request, with tests for what changed.
- Add what users will notice to `Unreleased` in [CHANGELOG.md](CHANGELOG.md).
- UI text goes in both languages, English and Brazilian Portuguese.
- Say why a new dependency is needed. Its licence must be compatible with MIT, and `pnpm notices` must find its text.
- For a UI change, include a screenshot with sample data (`pnpm dev:mock`).

## Releases

For the maintainer; signing and the updater are in [docs/release.md](docs/release.md).

1. Create `release/x.y.z` from `develop`. Set the version in `package.json` and `Cargo.toml`, update `Cargo.lock`, and move
   `Unreleased` in the changelog to the new version.
2. Merge into `main` with a merge commit. That publishes the version: CI, installers, tag and GitHub release.
3. Merge the release back into `develop`.

A hotfix does the same from `main`, on `hotfix/x.y.z`.

## Licence

Contributions are accepted under the repository's licence; see [LICENSE](LICENSE). Only submit work you have the right to
license that way.

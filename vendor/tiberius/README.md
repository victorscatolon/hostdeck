# tiberius, with one fix

Copy of [`tiberius` 0.13.0](https://crates.io/crates/tiberius/0.13.0) (MIT or Apache-2.0), without its
tests, examples and development dependencies. The workspace uses it through `[patch.crates-io]`.

**What changed.** `Client::cancel_query` read only one message after asking for the cancellation.
SQL Server answers with two: the end of the interrupted request and, separately, the
acknowledgement. The connection was left one answer behind and had to be discarded, along with the
user's open transaction and temporary tables. The changes are marked with `Portopus:` in
`src/tds/stream/token.rs` and `src/client/connection.rs`.

**When to delete it.** When a published version fixes `cancel_query`: remove this folder, the
`[patch.crates-io]` and `exclude` entries in the root `Cargo.toml`, and run
`cargo test -p portopus-db --test sqlserver -- --ignored`, which covers it.

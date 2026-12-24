# 0001: Foundation

**Context.** The original project plan (no longer in the repository) asks for phases with approvals, but ends by asking for
the complete development, with agents in parallel and without stopping. The final instruction
prevails: the pauses become records in this folder.

**Decisions**
- `ts-rs` instead of `specta`: `specta` 2 is still a release candidate; `ts-rs` 12 is stable.
- Entities are encrypted JSON records, with one HLC clock per field. The same format serves local storage and the
  sync merge, and the SQLite file exposes neither names nor IPs. Cost: searching happens in memory.
- All SQLite goes through `sqlx`, so that there are not two copies of `libsqlite3`.
- TypeScript 6.0: the current `typescript-eslint` does not accept 7 yet.
- The test MinIO comes from `cgr.dev/chainguard/minio`: the project stopped publishing open images on Docker Hub and Quay.

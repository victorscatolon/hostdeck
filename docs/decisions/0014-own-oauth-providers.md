# 0014: Our own clients for Google Drive, Dropbox and OneDrive

**Context.** OpenDAL has these services, but does not expose the replacement of the refresh token (Microsoft renews it)
nor allow pointing to a test server.

**Decision.** S3 and WebDAV use OpenDAL. The three OAuth services use `reqwest` directly, with only the calls to create,
read, list and delete.

**Consequence.** Renewed tokens are persisted and the whole flow can be tested locally. In exchange, changes to those
APIs are ours to maintain.

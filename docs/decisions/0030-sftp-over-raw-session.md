# 0030: SFTP over `RawSftpSession`, with names as bytes

**Context.** `russh-sftp`'s `SftpSession` hides the order of requests, the block size and the closing of handles. POSIX
names are bytes, but `FileEntry` uses `String`.

**Decision.** Use `RawSftpSession` 4.x directly. The `raw-string` feature stays on, and each byte that is not UTF-8
becomes a private-use character (U+EF80 to U+EFFF), reversibly. Each host has one session for browsing and up to four for
transfers; if the server refuses more channels, the existing ones are shared.

**Consequence.** Files whose names are invalid UTF-8 can be opened, copied and deleted. Cargo unifies features: in
workspace builds, `SftpString` is a type of its own for the other crates too, which should use `&str` for input and
`to_string()` for output.

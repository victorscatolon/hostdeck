# 0036: FTP and FTPS

**Context.** Shared hosting often only offers FTP, and many WinSCP sessions use that protocol.

**Decision.** A host has a protocol: SSH, FTP, FTPS (`AUTH TLS`) or implicit FTPS. The last three only have files; to the
rest of the app they are one more kind of `Endpoint`, with the same queue, editing and folder comparison. The client is our
own (`crates/transfer/src/ftp`), over `rustls`: we needed to control the reuse of the TLS session and what to do when the
server does not explain an error.

- **Security.** FTPS never falls back to FTP. The certificate is checked before the password is sent: if it is not from a
  recognised authority, the user approves the fingerprint, stored like an SSH server key, and a change blocks the
  connection. The address the server sends in `PASV` is ignored. Unencrypted FTP is allowed, with a warning in the form.
- **TLS 1.2 before 1.3.** Many servers require the data channel to resume the session of its own control connection. In 1.3
  each resumption spends a ticket, and uploads do not receive new ones. 1.3 is left for those that do not accept 1.2.
- **Connections.** Up to eight per host, reduced to what the server accepts. Idle ones are tested before use.
- **Links.** ProFTPD describes a link to a folder in `MLST` as a folder. Before deleting, when in doubt, the type comes from
  the listing of the parent folder, so as never to delete the content pointed to.
- **Upload.** Goes to a temporary file and is renamed at the end, after checking the size with `SIZE`. The data channel is
  only closed after the server closes it: closing earlier lost the end of the file.

**Consequences.** A file is read and written sequentially, so the speed on slow links depends on a single connection. The
owner is not preserved. During the upload, the temporary has the server's default permissions, even if the final file is
restricted. Without `MLSD`, listing dates come without seconds; the folder comparison fetches the exact one, one request per
file. Broken links do not show up in the list of servers that omit them, but are deleted with the folder. There is no active
mode or proxy. Tested against vsftpd and ProFTPD; not yet against IIS, FileZilla Server and Pure-FTPd.

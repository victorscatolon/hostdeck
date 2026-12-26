# 0060: Importing from WinSCP and DBeaver

**Context.** Both store passwords with ciphers whose key is known: WinSCP scrambles them in `WinSCP.ini`, and DBeaver uses
AES-128 with a fixed key published in its code. Only a master password in the source program really protects them.

**Decision.** `portopus-import` reads the files and writes to the vault. The preview only tells whether there is a password,
never its value. A password under a master password is not imported; on the host, it is asked on connecting. Jumps and tunnels
reuse hosts with the same address, port and user. WinSCP folders become groups; DBeaver's become tags, because databases have
no group. DBeaver's "dev" type is ignored, because it is the default of every new connection.

**Consequences.** FTP and FTPS sessions become files-only hosts (ADR 0036), without the tunnel. WebDAV, S3 and other databases
appear in the list, but cannot be chosen. Server keys are not imported: the first connection asks for verification. The Windows
registry, where an installed WinSCP keeps its sessions, is not read; the `.ini` has to be exported.

The folders of DBeaver are now groups: see [0062](0062-database-groups.md).

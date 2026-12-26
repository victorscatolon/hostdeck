# Security

Portopus keeps credentials and connects to servers and databases, so vulnerability reports are very welcome.

## Reporting a vulnerability

Report it privately through GitHub: open the repository's **Security** tab and choose **Report a vulnerability**, or go
straight to the [private report form](https://github.com/victorscatolon/portopus/security/advisories/new).

Do not describe a vulnerability in a public issue, pull request or commit.

Include, if you can:

- the version or commit, and the operating system;
- the steps, or a small proof of concept;
- what an attacker gains, and what they need to have first.

Use test data only: no real passwords, keys, vault files or hostnames. Test only on systems you own or are allowed to test.

The project has a single maintainer, so there is no guaranteed response time. Please keep the problem private until a fix is
available, and say whether you want to be credited.

## Supported versions

| Version | Supported |
|---|---|
| 0.1.x | yes |

The project is before 1.0: fixes go only to the latest version, and are not brought to older ones.

## In scope

- **Vault:** reading secrets without the master password, the recovery kit or the system keychain; flaws in key derivation,
  encryption, locking or backup files.
- **Leaks:** secrets in logs, error messages, temporary files or process arguments.
- **SSH and TLS:** accepting a changed server key or certificate, or an FTPS connection falling back to plain FTP.
- **Sync:** a storage provider, or someone with access to the storage, reading the data or tampering with it undetected.
- **Hostile servers and files:** file names, listings, terminal output, query results or imported files that write outside the
  chosen folder or run code.
- **Interface:** content that runs scripts in the app window or reaches commands it should not.
- **Database protections:** getting around read-only mode or the confirmation of destructive commands.
- **Distribution:** the updater, the installers and the build workflows.

## Out of scope

- An attacker who already controls your user account or system while the vault is unlocked.
- Unencrypted FTP and other insecure options that the user chose.
- Restoring a dump from an untrusted source: a dump is code, and the database client runs it.
- The credentials and the key in `docker/`, which only serve local test containers.
- Vulnerabilities in a server, database or storage provider. Report those to whoever makes them.
- Vulnerabilities in a dependency with no effect on Portopus. If there is an effect, report it.

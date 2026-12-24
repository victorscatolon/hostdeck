# 0020: SSH with `russh` 0.67 and `ring`

**Context.** The core needs an SSH client in Rust, async and without OpenSSL.

**Decision.** `russh` without its default features, with `ring`. Compression, CBC, 3DES, DSA and SHA-1 are left out, both
in MACs and in signatures: RSA only with SHA-2, in the host key and the user's. NIST ECDH goes at the end of the list,
for servers in FIPS mode. The cipher order is russh's: AES-GCM first gave no measured gain.

**Consequences.**
- Servers that only speak SHA-1 (OpenSSH before 7.2) are refused with a clear error.
- The `rsa` crate has the advisory RUSTSEC-2023-0071 (variable execution time), to be handled in `cargo audit`.
- russh does not read while it writes. Against a similar server, both sides hang with volume in both directions. The
  transport reads up to 16 MB ahead when the write blocks (`stream.rs`).
- At `debug` level, russh logs the agent's signature data. The app's log must limit `russh` to `warn`.

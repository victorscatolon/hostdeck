//! Vault cryptography. Does no I/O: the caller stores the [`VaultHeader`] and the encrypted
//! records.
//!
//! The password derives (Argon2id) a key that only encrypts the random data key. Changing the
//! password, or recovering with the kit, rewrites the header and never the records.
mod header;
mod key;
pub mod keychain;
mod recovery;

pub use header::{HEADER_VERSION, PasswordSlot, Vault, VaultHeader};
pub use key::{KdfParams, SealedKey, SymmetricKey};

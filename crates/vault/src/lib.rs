//! Criptografia do cofre. Não faz E/S: quem chama guarda o [`VaultHeader`] e os registros cifrados.
//!
//! A senha deriva (Argon2id) uma chave que só cifra a chave de dados aleatória. Trocar a senha,
//! ou recuperar pelo kit, regrava o cabeçalho e nunca os registros.
mod header;
mod key;
pub mod keychain;
mod recovery;

pub use header::{HEADER_VERSION, PasswordSlot, Vault, VaultHeader};
pub use key::{KdfParams, SealedKey, SymmetricKey};

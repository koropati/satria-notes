//! Pure business types and the ports the application layer depends on. No framework code here.
pub mod admin;
pub mod auth;
pub mod entry;
mod error;
pub mod events;
pub mod media;
mod user;

pub use error::DomainError;
pub use user::{Role, User, UserStatus};

/// Index token stored in `search_tokens` / `labels.name_bidx` (truncated HMAC-SHA256).
pub type BlindToken = [u8; 16];

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum CryptoError {
    #[error("encryption failed")]
    Encrypt,
    /// Wrong key, wrong AAD, tampered or malformed ciphertext: deliberately indistinguishable.
    #[error("decryption failed")]
    Decrypt,
}

/// Field-level AEAD with per-user keys derived from the master key and the user's `key_salt`.
pub trait Cipher: Send + Sync {
    /// `aad` binds the ciphertext to its location (`table:column:row_id`).
    fn encrypt(
        &self,
        user_salt: &[u8],
        aad: &[u8],
        plaintext: &[u8],
    ) -> Result<Vec<u8>, CryptoError>;
    fn decrypt(
        &self,
        user_salt: &[u8],
        aad: &[u8],
        ciphertext: &[u8],
    ) -> Result<Vec<u8>, CryptoError>;
}

/// Keyed blind index for searching encrypted text without storing plaintext.
pub trait BlindIndexer: Send + Sync {
    /// Tokens to store for a document: every word plus its prefixes, deduplicated.
    fn document_tokens(&self, user_salt: &[u8], text: &str) -> Vec<BlindToken>;
    /// Tokens a query must all match (AND semantics; each word matches as a prefix).
    fn query_tokens(&self, user_salt: &[u8], query: &str) -> Vec<BlindToken>;
    /// Exact-match token for a whole value (e.g. label name uniqueness), case/diacritic-insensitive.
    fn exact_token(&self, user_salt: &[u8], value: &str) -> BlindToken;
}

//! Pure business types and the ports the application layer depends on. No framework code here.
//!
//! End-to-end encryption: content arrives already encrypted by the client and is stored as
//! opaque bytes. The server never holds a key that can read notes, diary entries or media.
pub mod admin;
pub mod auth;
pub mod entry;
mod error;
pub mod events;
pub mod media;
pub mod push;
mod user;

pub use error::DomainError;
pub use user::{KdfParams, Role, User, UserStatus, WrappedKeys};

/// Search token computed by the client (truncated HMAC-SHA256 under the user's index key).
pub type BlindToken = [u8; 16];

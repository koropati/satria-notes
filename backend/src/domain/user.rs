use time::OffsetDateTime;
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Admin,
    User,
}

impl Role {
    pub fn as_str(self) -> &'static str {
        match self {
            Role::Admin => "admin",
            Role::User => "user",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "admin" => Some(Role::Admin),
            "user" => Some(Role::User),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UserStatus {
    Active,
    Suspended,
}

impl UserStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            UserStatus::Active => "active",
            UserStatus::Suspended => "suspended",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "active" => Some(UserStatus::Active),
            "suspended" => Some(UserStatus::Suspended),
            _ => None,
        }
    }
}

/// Argon2id parameters the client uses to turn the password into its master key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KdfParams {
    pub salt: Vec<u8>,
    /// Memory in KiB.
    pub m: i32,
    pub t: i32,
    pub p: i32,
}

impl KdfParams {
    pub const DEFAULT_M: i32 = 64 * 1024;
    pub const DEFAULT_T: i32 = 3;
    pub const DEFAULT_P: i32 = 1;

    pub fn with_salt(salt: Vec<u8>) -> Self {
        Self {
            salt,
            m: Self::DEFAULT_M,
            t: Self::DEFAULT_T,
            p: Self::DEFAULT_P,
        }
    }
}

/// The user's content key, only ever stored encrypted (by the password-derived key and by the
/// recovery key). `key_check` lets the server confirm a recovery used the same key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WrappedKeys {
    pub wrapped_key: Vec<u8>,
    pub recovery_wrapped_key: Vec<u8>,
    pub key_check: Vec<u8>,
}

#[derive(Debug, Clone)]
pub struct User {
    pub id: Uuid,
    pub email: String,
    pub name: String,
    /// Argon2id hash of the client-derived auth key (the server never sees the password).
    pub password_hash: String,
    pub role: Role,
    pub status: UserStatus,
    pub kdf: KdfParams,
    /// `None` until the client has set up encryption (seeded admin before first login).
    pub keys: Option<WrappedKeys>,
    /// Bumped on every profile-photo change (`None` = no photo); lets clients cache by version.
    pub avatar_version: Option<i32>,
    pub created_at: OffsetDateTime,
    pub last_login_at: Option<OffsetDateTime>,
}

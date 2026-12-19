//! Accounts and sessions under end-to-end encryption. The client derives an *auth key* from the
//! password (see migration 0002); the server only ever sees that key, hashes it with Argon2id,
//! and stores the user's content key wrapped by keys it does not have.
use std::sync::Arc;

use hmac::{Hmac, KeyInit, Mac};
use sha2::Sha256;
use subtle::ConstantTimeEq;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::domain::auth::{
    AccessTokens, Captcha, Claims, ClientKdf, Mailer, PasswordHasher, SessionStore, UserRepository,
};
use crate::domain::{DomainError, KdfParams, Role, User, UserStatus, WrappedKeys};

const CAPTCHA_REPLAY_TTL: u64 = 15 * 60;
const RESET_TTL_SECS: u64 = 30 * 60;
/// Invitations wait for the invitee to open the link; they are single-use like resets.
pub const INVITE_TTL_SECS: u64 = 7 * 24 * 3600;
const AUTH_KEY_LEN: usize = 32;
const SALT_LEN: usize = 16;
const KEY_CHECK_LEN: usize = 32;
/// AES-256-GCM of a 64-byte key: version(1) ‖ iv(12) ‖ 64 ‖ tag(16) = 93; allow format growth.
const WRAPPED_KEY_LEN: std::ops::RangeInclusive<usize> = 64..=512;

#[derive(Debug, Clone, serde::Serialize)]
pub struct UserView {
    pub id: Uuid,
    pub email: String,
    pub name: String,
    pub role: &'static str,
    /// `false` until the client has generated keys (seeded admin before first login).
    pub has_keys: bool,
    pub avatar_version: Option<i32>,
}

impl From<&User> for UserView {
    fn from(u: &User) -> Self {
        Self {
            id: u.id,
            email: u.email.clone(),
            name: u.name.clone(),
            role: u.role.as_str(),
            has_keys: u.keys.is_some(),
            avatar_version: u.avatar_version,
        }
    }
}

#[derive(Debug)]
pub struct AuthTokens {
    pub access_token: String,
    pub expires_in: u64,
    pub refresh_token: String,
    pub user: UserView,
    /// Content key wrapped by the password-derived key; the client unwraps it locally.
    pub wrapped_key: Option<Vec<u8>>,
}

/// What the client sends instead of a password: its derived auth key and the KDF it used.
#[derive(Debug, Clone)]
pub struct Credentials {
    pub auth_key: Vec<u8>,
    pub kdf: KdfParams,
}

pub enum ResetMode {
    /// The user still has the recovery key: same content key, re-wrapped for the new password.
    /// `key_check` proves it is the same key, so a typo cannot silently orphan their data.
    Recover {
        wrapped_key: Vec<u8>,
        key_check: Vec<u8>,
    },
    /// No recovery key: every entry, label and file is deleted and fresh keys are set.
    Wipe { keys: WrappedKeys },
}

pub struct AuthService {
    pub users: Arc<dyn UserRepository>,
    pub hasher: Arc<dyn PasswordHasher>,
    pub kdf: Arc<dyn ClientKdf>,
    pub sessions: Arc<dyn SessionStore>,
    pub tokens: Arc<dyn AccessTokens>,
    pub captcha: Arc<dyn Captcha>,
    pub mailer: Arc<dyn Mailer>,
    pub public_url: String,
    pub allow_registration: bool,
    /// Makes `prelogin` answers for unknown emails stable and indistinguishable.
    pub prelogin_secret: Vec<u8>,
}

fn invalid(msg: &str) -> DomainError {
    DomainError::Validation(msg.into())
}

pub fn normalize_email(email: &str) -> Result<String, DomainError> {
    let email = email.trim().to_lowercase();
    let valid = email.len() <= 254
        && email.split_once('@').is_some_and(|(local, domain)| {
            !local.is_empty() && domain.contains('.') && !domain.starts_with('.')
        })
        && !email.chars().any(char::is_whitespace);
    if valid {
        Ok(email)
    } else {
        Err(invalid("invalid email address"))
    }
}

/// Only checked where the server sees a password: the configured admin seed.
pub fn validate_password(password: &str) -> Result<(), DomainError> {
    match password.chars().count() {
        8..=128 => Ok(()),
        _ => Err(invalid("password must be 8 to 128 characters")),
    }
}

fn validate_name(name: &str) -> Result<String, DomainError> {
    let name = name.trim();
    match name.chars().count() {
        1..=100 => Ok(name.to_owned()),
        _ => Err(invalid("name must be 1 to 100 characters")),
    }
}

pub fn validate_credentials(c: &Credentials) -> Result<(), DomainError> {
    let k = &c.kdf;
    if c.auth_key.len() != AUTH_KEY_LEN {
        return Err(invalid("auth_key must be 32 bytes"));
    }
    if k.salt.len() != SALT_LEN {
        return Err(invalid("kdf salt must be 16 bytes"));
    }
    // Lower bounds stop a client from weakening its own password hashing below OWASP minimums.
    if !(19_456..=1_048_576).contains(&k.m) || !(1..=10).contains(&k.t) || !(1..=4).contains(&k.p) {
        return Err(invalid("kdf parameters out of range"));
    }
    Ok(())
}

fn validate_wrapped(key: &[u8]) -> Result<(), DomainError> {
    if WRAPPED_KEY_LEN.contains(&key.len()) {
        Ok(())
    } else {
        Err(invalid("wrapped key has an invalid size"))
    }
}

pub fn validate_keys(k: &WrappedKeys) -> Result<(), DomainError> {
    validate_wrapped(&k.wrapped_key)?;
    validate_wrapped(&k.recovery_wrapped_key)?;
    if k.key_check.len() != KEY_CHECK_LEN {
        return Err(invalid("key_check must be 32 bytes"));
    }
    Ok(())
}

/// The hasher works on strings; the auth key is fixed-length bytes, so hex is lossless.
fn secret(auth_key: &[u8]) -> String {
    hex::encode(auth_key)
}

impl AuthService {
    async fn check_captcha(&self, payload: &str) -> Result<(), DomainError> {
        let nonce = self.captcha.verify(payload).ok_or(DomainError::Captcha)?;
        if self
            .sessions
            .claim_once(&format!("captcha:{nonce}"), CAPTCHA_REPLAY_TTL)
            .await?
        {
            Ok(())
        } else {
            Err(DomainError::Captcha)
        }
    }

    async fn start_session(&self, user: &User) -> Result<AuthTokens, DomainError> {
        let (session, refresh_token) = self.sessions.create(user.id).await?;
        Ok(AuthTokens {
            access_token: self.tokens.issue(user, session.family)?,
            expires_in: self.tokens.ttl_secs(),
            refresh_token,
            user: user.into(),
            wrapped_key: user.keys.as_ref().map(|k| k.wrapped_key.clone()),
        })
    }

    /// KDF parameters for an email. Unknown emails get a salt derived from a server secret, so
    /// the answer is stable and looks like a real account (no enumeration).
    pub async fn prelogin(&self, email: &str) -> Result<KdfParams, DomainError> {
        let email = normalize_email(email)?;
        if let Some(u) = self.users.by_email(&email).await? {
            return Ok(u.kdf);
        }
        let Ok(mut mac) = Hmac::<Sha256>::new_from_slice(&self.prelogin_secret) else {
            unreachable!("HMAC accepts keys of any length");
        };
        mac.update(email.as_bytes());
        Ok(KdfParams::with_salt(
            mac.finalize().into_bytes()[..SALT_LEN].to_vec(),
        ))
    }

    pub async fn register(
        &self,
        name: &str,
        email: &str,
        creds: Credentials,
        keys: WrappedKeys,
        captcha: &str,
    ) -> Result<AuthTokens, DomainError> {
        if !self.allow_registration {
            return Err(DomainError::Forbidden("registration is disabled"));
        }
        let name = validate_name(name)?;
        let email = normalize_email(email)?;
        validate_credentials(&creds)?;
        validate_keys(&keys)?;
        self.check_captcha(captcha).await?;

        let user = User {
            id: Uuid::now_v7(),
            email,
            name,
            password_hash: self.hasher.hash(&secret(&creds.auth_key)).await?,
            role: Role::User,
            status: UserStatus::Active,
            kdf: creds.kdf,
            keys: Some(keys),
            avatar_version: None,
            created_at: OffsetDateTime::now_utc(),
            last_login_at: None,
        };
        self.users.create(&user).await?;
        self.start_session(&user).await
    }

    pub async fn login(
        &self,
        email: &str,
        auth_key: &[u8],
        captcha: &str,
    ) -> Result<AuthTokens, DomainError> {
        self.check_captcha(captcha).await?;
        let user = match normalize_email(email) {
            Ok(email) => self.users.by_email(&email).await?,
            Err(_) => None,
        };
        let ok = self
            .hasher
            .verify(
                &secret(auth_key),
                user.as_ref().map(|u| u.password_hash.as_str()),
            )
            .await?;
        let user = match user {
            Some(u) if ok => u,
            _ => return Err(DomainError::InvalidCredentials),
        };
        if user.status != UserStatus::Active {
            return Err(DomainError::Suspended);
        }
        self.users.touch_login(user.id).await?;
        self.start_session(&user).await
    }

    pub async fn refresh(&self, refresh_token: &str) -> Result<AuthTokens, DomainError> {
        let (session, refresh_token) = self
            .sessions
            .rotate(refresh_token)
            .await?
            .ok_or(DomainError::Unauthorized)?;
        let user = match self.users.by_id(session.user_id).await? {
            Some(u) if u.status == UserStatus::Active => u,
            _ => {
                self.sessions.revoke(&refresh_token).await?;
                return Err(DomainError::Unauthorized);
            }
        };
        Ok(AuthTokens {
            access_token: self.tokens.issue(&user, session.family)?,
            expires_in: self.tokens.ttl_secs(),
            refresh_token,
            wrapped_key: user.keys.as_ref().map(|k| k.wrapped_key.clone()),
            user: (&user).into(),
        })
    }

    pub async fn logout(&self, refresh_token: &str) -> Result<(), DomainError> {
        self.sessions.revoke(refresh_token).await
    }

    /// Verifies an access token and that it was not issued before a revocation.
    pub async fn authenticate(&self, access_token: &str) -> Result<Claims, DomainError> {
        let claims = self
            .tokens
            .verify(access_token)
            .ok_or(DomainError::Unauthorized)?;
        match self.sessions.min_iat(claims.user_id).await? {
            Some(min) if claims.issued_at < min => Err(DomainError::Unauthorized),
            _ => Ok(claims),
        }
    }

    async fn user(&self, user_id: Uuid) -> Result<User, DomainError> {
        self.users
            .by_id(user_id)
            .await?
            .ok_or(DomainError::Unauthorized)
    }

    pub async fn me(&self, user_id: Uuid) -> Result<UserView, DomainError> {
        Ok((&self.user(user_id).await?).into())
    }

    /// For unlocking on a device that has a session but no cached key: the client re-derives
    /// its key from the password and unwraps this locally.
    pub async fn my_keys(
        &self,
        user_id: Uuid,
    ) -> Result<(KdfParams, Option<Vec<u8>>), DomainError> {
        let u = self.user(user_id).await?;
        Ok((u.kdf, u.keys.map(|k| k.wrapped_key)))
    }

    /// First-time key setup for accounts created server-side (the admin seed).
    pub async fn init_keys(&self, user_id: Uuid, keys: WrappedKeys) -> Result<(), DomainError> {
        validate_keys(&keys)?;
        if self.users.init_keys(user_id, &keys).await? {
            Ok(())
        } else {
            Err(DomainError::Conflict("encryption keys are already set up"))
        }
    }

    /// New password, same content key (re-wrapped by the client). Every session is revoked and
    /// a fresh one is returned, so only this device stays signed in.
    pub async fn change_password(
        &self,
        user_id: Uuid,
        current_auth_key: &[u8],
        creds: Credentials,
        wrapped_key: Vec<u8>,
    ) -> Result<AuthTokens, DomainError> {
        validate_credentials(&creds)?;
        validate_wrapped(&wrapped_key)?;
        let user = self.user(user_id).await?;
        let Some(keys) = user.keys.clone() else {
            return Err(invalid("set up encryption before changing the password"));
        };
        self.verify_current(&user, current_auth_key).await?;
        let keys = WrappedKeys {
            wrapped_key,
            ..keys
        };
        let hash = self.hasher.hash(&secret(&creds.auth_key)).await?;
        self.users
            .set_credentials(user_id, &hash, &creds.kdf, Some(&keys))
            .await?;
        self.sessions.revoke_all(user_id).await?;
        self.start_session(&self.user(user_id).await?).await
    }

    async fn verify_current(&self, user: &User, auth_key: &[u8]) -> Result<(), DomainError> {
        if self
            .hasher
            .verify(&secret(auth_key), Some(&user.password_hash))
            .await?
        {
            Ok(())
        } else {
            Err(DomainError::InvalidCredentials)
        }
    }

    /// Name can change freely; a new email (the login identity) needs the current password.
    pub async fn update_profile(
        &self,
        user_id: Uuid,
        name: &str,
        email: &str,
        current_auth_key: Option<&[u8]>,
    ) -> Result<UserView, DomainError> {
        let name = validate_name(name)?;
        let email = normalize_email(email)?;
        let user = self.user(user_id).await?;
        if email != user.email {
            let key = current_auth_key
                .ok_or_else(|| invalid("enter your current password to change the email"))?;
            self.verify_current(&user, key).await?;
        }
        self.users.update_profile(user_id, &name, &email).await?;
        tracing::info!(user = %user_id, email_changed = email != user.email, "profile updated");
        self.me(user_id).await
    }

    /// Always succeeds from the caller's view (no account enumeration). The email is sent in
    /// the background so response time does not reveal whether the account exists.
    pub async fn forgot_password(&self, email: &str, captcha: &str) -> Result<(), DomainError> {
        self.check_captcha(captcha).await?;
        let Ok(email) = normalize_email(email) else {
            return Ok(());
        };
        let Some(user) = self.users.by_email(&email).await? else {
            return Ok(());
        };
        if user.status != UserStatus::Active {
            return Ok(());
        }
        self.send_reset(&user).await
    }

    async fn reset_link(&self, user_id: Uuid, ttl_secs: u64) -> Result<String, DomainError> {
        let token = self.sessions.issue_reset(user_id, ttl_secs).await?;
        Ok(format!(
            "{}/reset-password?token={token}",
            self.public_url.trim_end_matches('/')
        ))
    }

    /// In the background, so response time reveals nothing and SMTP hiccups do not fail the call.
    fn mail(&self, to: &str, subject: &'static str, body: String) {
        let mailer = Arc::clone(&self.mailer);
        let to = to.to_owned();
        tokio::spawn(async move {
            if let Err(e) = mailer.send(&to, subject, &body).await {
                tracing::error!(error = %e, subject, "email failed");
            }
        });
    }

    /// Also used by the admin "trigger password reset" action.
    pub async fn send_reset(&self, user: &User) -> Result<(), DomainError> {
        let link = self.reset_link(user.id, RESET_TTL_SECS).await?;
        let body = format!(
            "Hi {},\n\nUse this link within 30 minutes to set a new password:\n{link}\n\n\
             Your notes are end-to-end encrypted: keep your recovery key at hand to keep them.\n\
             If you did not ask for this, ignore this email; your password stays the same.\n",
            user.name
        );
        self.mail(&user.email, "Reset your Satria Notes password", body);
        Ok(())
    }

    /// Admin-created account. It has no usable password and no keys until the invitee opens the
    /// returned link (also emailed) and picks a password; their browser then creates the keys.
    pub async fn invite(
        &self,
        name: &str,
        email: &str,
        role: Role,
    ) -> Result<(User, String), DomainError> {
        let user = User {
            id: Uuid::now_v7(),
            email: normalize_email(email)?,
            name: validate_name(name)?,
            password_hash: self
                .hasher
                .hash(&secret(&rand::random::<[u8; AUTH_KEY_LEN]>()))
                .await?,
            role,
            status: UserStatus::Active,
            kdf: KdfParams::with_salt(rand::random::<[u8; SALT_LEN]>().to_vec()),
            keys: None,
            avatar_version: None,
            created_at: OffsetDateTime::now_utc(),
            last_login_at: None,
        };
        self.users.create(&user).await?;
        let link = self.reset_link(user.id, INVITE_TTL_SECS).await?;
        let body = format!(
            "Hi {},\n\nAn account on Satria Notes was created for you. Open this link within \
             7 days to choose your password:\n{link}\n\n\
             Your notes will be end-to-end encrypted. You will get a recovery key: keep it safe.\n",
            user.name
        );
        self.mail(&user.email, "Your Satria Notes account", body);
        Ok((user, link))
    }

    async fn reset_user(&self, token: &str) -> Result<User, DomainError> {
        let id = self
            .sessions
            .peek_reset(token)
            .await?
            .ok_or_else(|| invalid("reset link is invalid or expired"))?;
        self.users
            .by_id(id)
            .await?
            .ok_or_else(|| invalid("reset link is invalid or expired"))
    }

    /// What the reset page needs before asking for the recovery key (token is not used up).
    pub async fn reset_info(
        &self,
        token: &str,
    ) -> Result<(Option<Vec<u8>>, Option<Vec<u8>>), DomainError> {
        let u = self.reset_user(token).await?;
        Ok(match u.keys {
            Some(k) => (Some(k.recovery_wrapped_key), Some(k.key_check)),
            None => (None, None),
        })
    }

    pub async fn reset_password(
        &self,
        token: &str,
        creds: Credentials,
        mode: ResetMode,
    ) -> Result<(), DomainError> {
        validate_credentials(&creds)?;
        let user = self.reset_user(token).await?;
        // Validate everything before using the token, so a wrong recovery key can be retried.
        let keys = match &mode {
            ResetMode::Recover {
                wrapped_key,
                key_check,
            } => {
                validate_wrapped(wrapped_key)?;
                let Some(current) = &user.keys else {
                    return Err(invalid("this account has no recovery key yet"));
                };
                if !bool::from(current.key_check.ct_eq(key_check)) {
                    return Err(invalid("the recovery key does not match this account"));
                }
                WrappedKeys {
                    wrapped_key: wrapped_key.clone(),
                    ..current.clone()
                }
            }
            ResetMode::Wipe { keys } => {
                validate_keys(keys)?;
                keys.clone()
            }
        };
        if self.sessions.consume_reset(token).await? != Some(user.id) {
            return Err(invalid("reset link is invalid or expired"));
        }
        if matches!(mode, ResetMode::Wipe { .. }) {
            self.users.wipe_content(user.id).await?;
        }
        let hash = self.hasher.hash(&secret(&creds.auth_key)).await?;
        self.users
            .set_credentials(user.id, &hash, &creds.kdf, Some(&keys))
            .await?;
        self.sessions.revoke_all(user.id).await
    }

    /// Idempotent: creates the admin only if no account uses `email`. Never overwrites. The
    /// account gets its encryption keys from the browser on first login.
    pub async fn seed_admin(
        &self,
        name: &str,
        email: &str,
        password: &str,
    ) -> Result<bool, DomainError> {
        let email = normalize_email(email)?;
        if self.users.by_email(&email).await?.is_some() {
            return Ok(false);
        }
        validate_password(password)?;
        let kdf = KdfParams::with_salt(rand::random::<[u8; SALT_LEN]>().to_vec());
        let auth_key = self.kdf.auth_key(password, &kdf).await?;
        let user = User {
            id: Uuid::now_v7(),
            email,
            name: validate_name(name)?,
            password_hash: self.hasher.hash(&secret(&auth_key)).await?,
            role: Role::Admin,
            status: UserStatus::Active,
            kdf,
            keys: None,
            avatar_version: None,
            created_at: OffsetDateTime::now_utc(),
            last_login_at: None,
        };
        match self.users.create(&user).await {
            Ok(()) => Ok(true),
            // Another instance seeded it concurrently.
            Err(DomainError::Conflict(_)) => Ok(false),
            Err(e) => Err(e),
        }
    }
}

#[cfg(test)]
mod tests {
    //! Use cases against in-memory fakes; the Redis/Postgres adapters are covered by
    //! integration tests in `tests/`.
    use std::collections::HashMap;
    use std::sync::Mutex;

    use async_trait::async_trait;

    use super::*;
    use crate::domain::auth::Session;

    #[derive(Default)]
    struct Users(Mutex<HashMap<Uuid, User>>);

    #[async_trait]
    impl UserRepository for Users {
        async fn create(&self, user: &User) -> Result<(), DomainError> {
            let mut m = self.0.lock().unwrap();
            if m.values().any(|u| u.email == user.email) {
                return Err(DomainError::Conflict("email already registered"));
            }
            m.insert(user.id, user.clone());
            Ok(())
        }
        async fn by_email(&self, email: &str) -> Result<Option<User>, DomainError> {
            Ok(self
                .0
                .lock()
                .unwrap()
                .values()
                .find(|u| u.email == email)
                .cloned())
        }
        async fn by_id(&self, id: Uuid) -> Result<Option<User>, DomainError> {
            Ok(self.0.lock().unwrap().get(&id).cloned())
        }
        async fn set_credentials(
            &self,
            id: Uuid,
            hash: &str,
            kdf: &KdfParams,
            keys: Option<&WrappedKeys>,
        ) -> Result<(), DomainError> {
            if let Some(u) = self.0.lock().unwrap().get_mut(&id) {
                u.password_hash = hash.into();
                u.kdf = kdf.clone();
                if let Some(k) = keys {
                    u.keys = Some(k.clone());
                }
            }
            Ok(())
        }
        async fn init_keys(&self, id: Uuid, keys: &WrappedKeys) -> Result<bool, DomainError> {
            let mut m = self.0.lock().unwrap();
            let u = m.get_mut(&id).unwrap();
            if u.keys.is_some() {
                return Ok(false);
            }
            u.keys = Some(keys.clone());
            Ok(true)
        }
        async fn wipe_content(&self, _: Uuid) -> Result<(), DomainError> {
            Ok(())
        }
        async fn update_profile(
            &self,
            id: Uuid,
            name: &str,
            email: &str,
        ) -> Result<(), DomainError> {
            let mut m = self.0.lock().unwrap();
            if m.values().any(|u| u.email == email && u.id != id) {
                return Err(DomainError::Conflict("email already registered"));
            }
            let u = m.get_mut(&id).unwrap();
            u.name = name.into();
            u.email = email.into();
            Ok(())
        }
        async fn set_avatar(&self, id: Uuid, present: bool) -> Result<Option<i32>, DomainError> {
            let mut m = self.0.lock().unwrap();
            let u = m.get_mut(&id).unwrap();
            u.avatar_version = present.then(|| u.avatar_version.unwrap_or(0) + 1);
            Ok(u.avatar_version)
        }
        async fn touch_login(&self, _: Uuid) -> Result<(), DomainError> {
            Ok(())
        }
        async fn count(&self) -> Result<i64, DomainError> {
            Ok(self.0.lock().unwrap().len() as i64)
        }
    }

    /// "Hash" = prefix; verifying `None` always fails, like a dummy hash would.
    struct PlainHasher;
    #[async_trait]
    impl PasswordHasher for PlainHasher {
        async fn hash(&self, p: &str) -> Result<String, DomainError> {
            Ok(format!("h:{p}"))
        }
        async fn verify(&self, p: &str, h: Option<&str>) -> Result<bool, DomainError> {
            Ok(h == Some(format!("h:{p}").as_str()))
        }
    }

    /// Deterministic stand-in for Argon2id+HKDF: password bytes padded to 32.
    struct FakeKdf;
    #[async_trait]
    impl ClientKdf for FakeKdf {
        async fn auth_key(&self, password: &str, _: &KdfParams) -> Result<Vec<u8>, DomainError> {
            Ok(fake_auth(password))
        }
    }

    fn fake_auth(password: &str) -> Vec<u8> {
        let mut k = password.as_bytes().to_vec();
        k.resize(32, b'.');
        k
    }

    fn creds(password: &str) -> Credentials {
        Credentials {
            auth_key: fake_auth(password),
            kdf: KdfParams::with_salt(vec![1; 16]),
        }
    }

    fn keys(tag: u8) -> WrappedKeys {
        WrappedKeys {
            wrapped_key: vec![tag; 93],
            recovery_wrapped_key: vec![tag + 1; 93],
            key_check: vec![tag + 2; 32],
        }
    }

    #[derive(Default)]
    struct Sessions {
        claimed: Mutex<Vec<String>>,
        resets: Mutex<HashMap<String, Uuid>>,
        revoked_all: Mutex<Vec<Uuid>>,
    }
    #[async_trait]
    impl SessionStore for Sessions {
        async fn create(&self, user_id: Uuid) -> Result<(Session, String), DomainError> {
            let s = Session {
                user_id,
                family: Uuid::now_v7(),
            };
            Ok((s, format!("rt-{}", s.family)))
        }
        async fn rotate(&self, _: &str) -> Result<Option<(Session, String)>, DomainError> {
            Ok(None)
        }
        async fn revoke(&self, _: &str) -> Result<(), DomainError> {
            Ok(())
        }
        async fn revoke_all(&self, user_id: Uuid) -> Result<(), DomainError> {
            self.revoked_all.lock().unwrap().push(user_id);
            Ok(())
        }
        async fn min_iat(&self, _: Uuid) -> Result<Option<i64>, DomainError> {
            Ok(None)
        }
        async fn issue_reset(&self, user_id: Uuid, _: u64) -> Result<String, DomainError> {
            let t = format!("reset-{user_id}");
            self.resets.lock().unwrap().insert(t.clone(), user_id);
            Ok(t)
        }
        async fn consume_reset(&self, token: &str) -> Result<Option<Uuid>, DomainError> {
            Ok(self.resets.lock().unwrap().remove(token))
        }
        async fn peek_reset(&self, token: &str) -> Result<Option<Uuid>, DomainError> {
            Ok(self.resets.lock().unwrap().get(token).copied())
        }
        async fn issue_ws_ticket(&self, _: Uuid) -> Result<String, DomainError> {
            Ok("ticket".into())
        }
        async fn consume_ws_ticket(&self, _: &str) -> Result<Option<Uuid>, DomainError> {
            Ok(None)
        }
        async fn claim_once(&self, key: &str, _: u64) -> Result<bool, DomainError> {
            let mut c = self.claimed.lock().unwrap();
            if c.iter().any(|k| k == key) {
                return Ok(false);
            }
            c.push(key.into());
            Ok(true)
        }
    }

    struct FakeTokens;
    impl AccessTokens for FakeTokens {
        fn issue(&self, user: &User, session: Uuid) -> Result<String, DomainError> {
            Ok(format!("{}|{}", user.id, session))
        }
        fn verify(&self, _: &str) -> Option<Claims> {
            None
        }
        fn ttl_secs(&self) -> u64 {
            600
        }
    }

    /// Any payload starting with "ok:" is a valid solution whose nonce is the rest.
    struct FakeCaptcha;
    impl Captcha for FakeCaptcha {
        fn challenge(&self) -> Result<serde_json::Value, DomainError> {
            Ok(serde_json::json!({}))
        }
        fn verify(&self, payload: &str) -> Option<String> {
            payload.strip_prefix("ok:").map(str::to_owned)
        }
    }

    #[derive(Default)]
    struct Outbox(Mutex<Vec<(String, String)>>);
    #[async_trait]
    impl Mailer for Outbox {
        async fn send(&self, to: &str, _: &str, body: &str) -> Result<(), DomainError> {
            self.0.lock().unwrap().push((to.into(), body.into()));
            Ok(())
        }
    }

    struct Harness {
        svc: AuthService,
        users: Arc<Users>,
        sessions: Arc<Sessions>,
        outbox: Arc<Outbox>,
    }

    fn harness(allow_registration: bool) -> Harness {
        let users = Arc::new(Users::default());
        let sessions = Arc::new(Sessions::default());
        let outbox = Arc::new(Outbox::default());
        let svc = AuthService {
            users: users.clone(),
            hasher: Arc::new(PlainHasher),
            kdf: Arc::new(FakeKdf),
            sessions: sessions.clone(),
            tokens: Arc::new(FakeTokens),
            captcha: Arc::new(FakeCaptcha),
            mailer: outbox.clone(),
            public_url: "https://notes.test/".into(),
            allow_registration,
            prelogin_secret: b"prelogin".to_vec(),
        };
        Harness {
            svc,
            users,
            sessions,
            outbox,
        }
    }

    async fn registered(h: &Harness, email: &str) -> Uuid {
        h.svc
            .register("A", email, creds("password1"), keys(10), "ok:reg")
            .await
            .unwrap()
            .user
            .id
    }

    #[test]
    fn credential_and_key_validation() {
        assert!(validate_credentials(&creds("x")).is_ok());
        let mut weak = creds("x");
        weak.kdf.m = 1024;
        assert!(
            validate_credentials(&weak).is_err(),
            "cannot weaken the KDF"
        );
        let mut short = creds("x");
        short.auth_key.truncate(16);
        assert!(validate_credentials(&short).is_err());
        let mut bad = keys(1);
        bad.key_check.truncate(10);
        assert!(validate_keys(&bad).is_err());
        assert_eq!(
            normalize_email("  Ana@Example.COM ").unwrap(),
            "ana@example.com"
        );
    }

    #[tokio::test]
    async fn register_login_and_wrapped_key() {
        let h = harness(true);
        let t = h
            .svc
            .register(" Ana ", "Ana@x.com", creds("password1"), keys(10), "ok:1")
            .await
            .unwrap();
        assert_eq!(
            (t.user.email.as_str(), t.user.has_keys),
            ("ana@x.com", true)
        );
        let t = h
            .svc
            .login("ANA@x.com", &fake_auth("password1"), "ok:2")
            .await
            .unwrap();
        assert_eq!(t.wrapped_key, Some(vec![10; 93]));
        assert!(matches!(
            h.svc.login("ana@x.com", &fake_auth("nope"), "ok:3").await,
            Err(DomainError::InvalidCredentials)
        ));
        let stored = h.users.by_email("ana@x.com").await.unwrap().unwrap();
        assert!(
            !stored.password_hash.contains("password1"),
            "the server never stores (or sees) the password"
        );
    }

    #[tokio::test]
    async fn prelogin_hides_which_emails_exist() {
        let h = harness(true);
        registered(&h, "real@x.com").await;
        let real = h.svc.prelogin("real@x.com").await.unwrap();
        assert_eq!(real.salt, vec![1; 16]);
        let ghost = h.svc.prelogin("ghost@x.com").await.unwrap();
        assert_eq!(
            ghost,
            h.svc.prelogin("Ghost@x.com").await.unwrap(),
            "stable"
        );
        assert_ne!(ghost, h.svc.prelogin("other@x.com").await.unwrap());
        assert_eq!((ghost.salt.len(), ghost.m), (16, KdfParams::DEFAULT_M));
    }

    #[tokio::test]
    async fn captcha_and_registration_rules() {
        let h = harness(true);
        assert!(matches!(
            h.svc
                .register("A", "a@x.com", creds("p"), keys(1), "bad")
                .await,
            Err(DomainError::Captcha)
        ));
        registered(&h, "a@x.com").await;
        assert!(matches!(
            h.svc
                .login("a@x.com", &fake_auth("password1"), "ok:reg")
                .await,
            Err(DomainError::Captcha)
        ));
        assert!(matches!(
            h.svc
                .register("B", "A@x.com", creds("p"), keys(1), "ok:2")
                .await,
            Err(DomainError::Conflict(_))
        ));
        assert!(matches!(
            harness(false)
                .svc
                .register("A", "a@x.com", creds("p"), keys(1), "ok:1")
                .await,
            Err(DomainError::Forbidden(_))
        ));
    }

    #[tokio::test]
    async fn suspended_users_cannot_log_in() {
        let h = harness(true);
        let id = registered(&h, "a@x.com").await;
        h.users.0.lock().unwrap().get_mut(&id).unwrap().status = UserStatus::Suspended;
        assert!(matches!(
            h.svc
                .login("a@x.com", &fake_auth("password1"), "ok:2")
                .await,
            Err(DomainError::Suspended)
        ));
    }

    #[tokio::test]
    async fn reset_with_recovery_key_keeps_the_content_key() {
        let h = harness(true);
        let id = registered(&h, "a@x.com").await;
        h.svc.forgot_password("ghost@x.com", "ok:2").await.unwrap();
        h.svc.forgot_password("A@X.com", "ok:3").await.unwrap();
        for _ in 0..10 {
            tokio::task::yield_now().await;
        }
        assert_eq!(h.outbox.0.lock().unwrap().len(), 1);
        let token = format!("reset-{id}");

        let (recovery, check) = h.svc.reset_info(&token).await.unwrap();
        assert_eq!(
            (recovery, check.clone()),
            (Some(vec![11; 93]), Some(vec![12; 32]))
        );

        let wrong = ResetMode::Recover {
            wrapped_key: vec![50; 93],
            key_check: vec![0; 32],
        };
        assert!(
            h.svc
                .reset_password(&token, creds("new-pass"), wrong)
                .await
                .is_err()
        );
        assert!(
            h.svc.reset_info(&token).await.is_ok(),
            "a wrong recovery key does not burn the link"
        );

        let right = ResetMode::Recover {
            wrapped_key: vec![50; 93],
            key_check: check.unwrap(),
        };
        h.svc
            .reset_password(&token, creds("new-pass"), right)
            .await
            .unwrap();
        let u = h.users.by_id(id).await.unwrap().unwrap();
        let k = u.keys.unwrap();
        assert_eq!(
            k.wrapped_key,
            vec![50; 93],
            "re-wrapped for the new password"
        );
        assert_eq!(
            k.recovery_wrapped_key,
            vec![11; 93],
            "recovery wrap unchanged"
        );
        assert_eq!(*h.sessions.revoked_all.lock().unwrap(), vec![id]);
        assert!(h.svc.reset_info(&token).await.is_err(), "single use");
        h.svc
            .login("a@x.com", &fake_auth("new-pass"), "ok:4")
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn reset_without_recovery_key_wipes_and_sets_new_keys() {
        let h = harness(true);
        let id = registered(&h, "a@x.com").await;
        let token = h.sessions.issue_reset(id, 60).await.unwrap();
        let mode = ResetMode::Wipe { keys: keys(70) };
        h.svc
            .reset_password(&token, creds("fresh-pass"), mode)
            .await
            .unwrap();
        assert_eq!(
            h.users.by_id(id).await.unwrap().unwrap().keys,
            Some(keys(70))
        );
    }

    #[tokio::test]
    async fn seeded_admin_sets_keys_once_and_changes_password() {
        let h = harness(false);
        assert!(
            h.svc
                .seed_admin("Root", "Root@x.com", "password1")
                .await
                .unwrap()
        );
        assert!(
            !h.svc
                .seed_admin("Root", "root@x.com", "other-pass")
                .await
                .unwrap()
        );
        let t = h
            .svc
            .login("root@x.com", &fake_auth("password1"), "ok:1")
            .await
            .unwrap();
        assert_eq!(
            (t.user.role, t.user.has_keys, t.wrapped_key),
            ("admin", false, None)
        );
        let id = t.user.id;
        h.svc.init_keys(id, keys(20)).await.unwrap();
        assert!(matches!(
            h.svc.init_keys(id, keys(30)).await,
            Err(DomainError::Conflict(_))
        ));

        assert!(matches!(
            h.svc
                .change_password(id, &fake_auth("wrong"), creds("password2"), vec![9; 93])
                .await,
            Err(DomainError::InvalidCredentials)
        ));
        h.svc
            .change_password(id, &fake_auth("password1"), creds("password2"), vec![9; 93])
            .await
            .unwrap();
        let k = h.users.by_id(id).await.unwrap().unwrap().keys.unwrap();
        assert_eq!((k.wrapped_key, k.key_check), (vec![9; 93], vec![22; 32]));
        h.svc
            .login("root@x.com", &fake_auth("password2"), "ok:2")
            .await
            .unwrap();
    }
}

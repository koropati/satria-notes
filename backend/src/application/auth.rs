use std::sync::Arc;

use time::OffsetDateTime;
use uuid::Uuid;

use crate::domain::auth::{
    AccessTokens, Captcha, Claims, Mailer, PasswordHasher, SessionStore, UserRepository,
};
use crate::domain::{DomainError, Role, User, UserStatus};

const CAPTCHA_REPLAY_TTL: u64 = 15 * 60;

#[derive(Debug, Clone, serde::Serialize)]
pub struct UserView {
    pub id: Uuid,
    pub email: String,
    pub name: String,
    pub role: &'static str,
}

impl From<&User> for UserView {
    fn from(u: &User) -> Self {
        Self {
            id: u.id,
            email: u.email.clone(),
            name: u.name.clone(),
            role: u.role.as_str(),
        }
    }
}

#[derive(Debug)]
pub struct AuthTokens {
    pub access_token: String,
    pub expires_in: u64,
    pub refresh_token: String,
    pub user: UserView,
}

pub struct AuthService {
    pub users: Arc<dyn UserRepository>,
    pub hasher: Arc<dyn PasswordHasher>,
    pub sessions: Arc<dyn SessionStore>,
    pub tokens: Arc<dyn AccessTokens>,
    pub captcha: Arc<dyn Captcha>,
    pub mailer: Arc<dyn Mailer>,
    pub public_url: String,
    pub allow_registration: bool,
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
        Err(DomainError::Validation("invalid email address".into()))
    }
}

pub fn validate_password(password: &str) -> Result<(), DomainError> {
    match password.chars().count() {
        8..=128 => Ok(()),
        _ => Err(DomainError::Validation(
            "password must be 8 to 128 characters".into(),
        )),
    }
}

fn validate_name(name: &str) -> Result<String, DomainError> {
    let name = name.trim();
    match name.chars().count() {
        1..=100 => Ok(name.to_owned()),
        _ => Err(DomainError::Validation(
            "name must be 1 to 100 characters".into(),
        )),
    }
}

fn new_user(name: String, email: String, password_hash: String, role: Role) -> User {
    User {
        id: Uuid::now_v7(),
        email,
        name,
        password_hash,
        role,
        status: UserStatus::Active,
        key_salt: rand::random::<[u8; 32]>().to_vec(),
        created_at: OffsetDateTime::now_utc(),
        last_login_at: None,
    }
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
        })
    }

    pub async fn register(
        &self,
        name: &str,
        email: &str,
        password: &str,
        captcha: &str,
    ) -> Result<AuthTokens, DomainError> {
        if !self.allow_registration {
            return Err(DomainError::Forbidden("registration is disabled"));
        }
        let name = validate_name(name)?;
        let email = normalize_email(email)?;
        validate_password(password)?;
        self.check_captcha(captcha).await?;

        let user = new_user(name, email, self.hasher.hash(password).await?, Role::User);
        self.users.create(&user).await?;
        self.start_session(&user).await
    }

    pub async fn login(
        &self,
        email: &str,
        password: &str,
        captcha: &str,
    ) -> Result<AuthTokens, DomainError> {
        self.check_captcha(captcha).await?;
        let user = match normalize_email(email) {
            Ok(email) => self.users.by_email(&email).await?,
            Err(_) => None,
        };
        let ok = self
            .hasher
            .verify(password, user.as_ref().map(|u| u.password_hash.as_str()))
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

    pub async fn me(&self, user_id: Uuid) -> Result<UserView, DomainError> {
        self.users
            .by_id(user_id)
            .await?
            .map(|u| (&u).into())
            .ok_or(DomainError::Unauthorized)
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

    /// Also used by the admin "trigger password reset" action.
    pub async fn send_reset(&self, user: &User) -> Result<(), DomainError> {
        let token = self.sessions.issue_reset(user.id).await?;
        let link = format!(
            "{}/reset-password?token={token}",
            self.public_url.trim_end_matches('/')
        );
        let body = format!(
            "Hi {},\n\nUse this link within 30 minutes to set a new password:\n{link}\n\n\
             If you did not ask for this, ignore this email; your password stays the same.\n",
            user.name
        );
        let mailer = Arc::clone(&self.mailer);
        let to = user.email.clone();
        tokio::spawn(async move {
            if let Err(e) = mailer
                .send(&to, "Reset your Satria Notes password", &body)
                .await
            {
                tracing::error!(error = %e, "password reset email failed");
            }
        });
        Ok(())
    }

    pub async fn reset_password(&self, token: &str, password: &str) -> Result<(), DomainError> {
        validate_password(password)?;
        let user_id =
            self.sessions.consume_reset(token).await?.ok_or_else(|| {
                DomainError::Validation("reset link is invalid or expired".into())
            })?;
        let hash = self.hasher.hash(password).await?;
        self.users.set_password(user_id, &hash).await?;
        self.sessions.revoke_all(user_id).await
    }

    /// Idempotent: creates the admin only if no account uses `email`. Never overwrites.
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
        let user = new_user(
            validate_name(name)?,
            email,
            self.hasher.hash(password).await?,
            Role::Admin,
        );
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
        async fn set_password(&self, id: Uuid, hash: &str) -> Result<(), DomainError> {
            if let Some(u) = self.0.lock().unwrap().get_mut(&id) {
                u.password_hash = hash.into();
            }
            Ok(())
        }
        async fn touch_login(&self, _: Uuid) -> Result<(), DomainError> {
            Ok(())
        }
        async fn count(&self) -> Result<i64, DomainError> {
            Ok(self.0.lock().unwrap().len() as i64)
        }
        async fn key_salt(&self, id: Uuid) -> Result<Option<Vec<u8>>, DomainError> {
            Ok(self.0.lock().unwrap().get(&id).map(|u| u.key_salt.clone()))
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
        async fn issue_reset(&self, user_id: Uuid) -> Result<String, DomainError> {
            let t = format!("reset-{user_id}");
            self.resets.lock().unwrap().insert(t.clone(), user_id);
            Ok(t)
        }
        async fn consume_reset(&self, token: &str) -> Result<Option<Uuid>, DomainError> {
            Ok(self.resets.lock().unwrap().remove(token))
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
            sessions: sessions.clone(),
            tokens: Arc::new(FakeTokens),
            captcha: Arc::new(FakeCaptcha),
            mailer: outbox.clone(),
            public_url: "https://notes.test/".into(),
            allow_registration,
        };
        Harness {
            svc,
            users,
            sessions,
            outbox,
        }
    }

    #[test]
    fn email_and_password_rules() {
        assert_eq!(
            normalize_email("  Ana@Example.COM ").unwrap(),
            "ana@example.com"
        );
        for bad in [
            "",
            "ana",
            "@x.com",
            "ana@localhost",
            "a b@x.com",
            "ana@.com",
        ] {
            assert!(normalize_email(bad).is_err(), "{bad}");
        }
        assert!(validate_password("1234567").is_err());
        assert!(validate_password("12345678").is_ok());
        assert!(validate_password(&"x".repeat(129)).is_err());
    }

    #[tokio::test]
    async fn register_then_login() {
        let h = harness(true);
        let t = h
            .svc
            .register(" Ana ", "Ana@x.com", "password1", "ok:1")
            .await
            .unwrap();
        assert_eq!(t.user.email, "ana@x.com");
        assert_eq!(t.user.name, "Ana");
        assert_eq!(t.user.role, "user");

        let t = h.svc.login("ANA@x.com", "password1", "ok:2").await.unwrap();
        assert_eq!(t.user.email, "ana@x.com");
        assert!(matches!(
            h.svc.login("ana@x.com", "wrong-pass", "ok:3").await,
            Err(DomainError::InvalidCredentials)
        ));
        assert!(matches!(
            h.svc.login("nobody@x.com", "password1", "ok:4").await,
            Err(DomainError::InvalidCredentials)
        ));
    }

    #[tokio::test]
    async fn captcha_required_and_single_use() {
        let h = harness(true);
        assert!(matches!(
            h.svc.register("A", "a@x.com", "password1", "bad").await,
            Err(DomainError::Captcha)
        ));
        h.svc
            .register("A", "a@x.com", "password1", "ok:n1")
            .await
            .unwrap();
        assert!(matches!(
            h.svc.login("a@x.com", "password1", "ok:n1").await,
            Err(DomainError::Captcha)
        ));
    }

    #[tokio::test]
    async fn duplicate_email_and_closed_registration() {
        let h = harness(true);
        h.svc
            .register("A", "a@x.com", "password1", "ok:1")
            .await
            .unwrap();
        assert!(matches!(
            h.svc.register("B", "A@x.com", "password2", "ok:2").await,
            Err(DomainError::Conflict(_))
        ));
        assert!(matches!(
            harness(false)
                .svc
                .register("A", "a@x.com", "password1", "ok:1")
                .await,
            Err(DomainError::Forbidden(_))
        ));
    }

    #[tokio::test]
    async fn suspended_user_cannot_login_but_wrong_password_reveals_nothing() {
        let h = harness(true);
        let id = h
            .svc
            .register("A", "a@x.com", "password1", "ok:1")
            .await
            .unwrap()
            .user
            .id;
        h.users.0.lock().unwrap().get_mut(&id).unwrap().status = UserStatus::Suspended;
        assert!(matches!(
            h.svc.login("a@x.com", "password1", "ok:2").await,
            Err(DomainError::Suspended)
        ));
        assert!(matches!(
            h.svc.login("a@x.com", "nope-nope", "ok:3").await,
            Err(DomainError::InvalidCredentials)
        ));
    }

    #[tokio::test]
    async fn forgot_and_reset_password() {
        let h = harness(true);
        let id = h
            .svc
            .register("A", "a@x.com", "password1", "ok:1")
            .await
            .unwrap()
            .user
            .id;

        h.svc.forgot_password("nobody@x.com", "ok:2").await.unwrap();
        h.svc.forgot_password("A@X.com", "ok:3").await.unwrap();
        tokio::task::yield_now().await;
        let mails = h.outbox.0.lock().unwrap().clone();
        assert_eq!(mails.len(), 1, "only the existing account gets mail");
        let token = format!("reset-{id}");
        assert!(
            mails[0]
                .1
                .contains(&format!("https://notes.test/reset-password?token={token}"))
        );

        assert!(h.svc.reset_password(&token, "short").await.is_err());
        h.svc.reset_password(&token, "password2").await.unwrap();
        assert_eq!(*h.sessions.revoked_all.lock().unwrap(), vec![id]);
        assert!(
            h.svc.reset_password(&token, "password3").await.is_err(),
            "single use"
        );
        h.svc.login("a@x.com", "password2", "ok:4").await.unwrap();
    }

    #[tokio::test]
    async fn seed_admin_is_idempotent_and_never_overwrites() {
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
        assert_eq!(h.users.count().await.unwrap(), 1);
        let t = h
            .svc
            .login("root@x.com", "password1", "ok:1")
            .await
            .unwrap();
        assert_eq!(t.user.role, "admin");
    }
}

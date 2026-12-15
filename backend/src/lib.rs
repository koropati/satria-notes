//! Satria Notes server. Layers: `domain` (pure) ← `application` ← `infrastructure` / `presentation`.
pub mod application;
pub mod config;
pub mod domain;
pub mod infrastructure;
pub mod presentation;

use std::sync::Arc;

use sqlx::PgPool;

use application::auth::AuthService;
use application::entries::EntryService;
use config::Config;
use domain::auth::Mailer;
use infrastructure::crypto::{HmacBlindIndexer, KeyDeriver, XChaChaCipher};
use infrastructure::{captcha, jwt, mailer, password, pg_entries, pg_users, realtime, redis_store};
use presentation::AppState;

pub type BoxError = Box<dyn std::error::Error + Send + Sync>;

/// Composition root: the only place concrete adapters are chosen. `mailer` overrides SMTP
/// (tests); `redis_prefix` namespaces every key (production uses `notes:`).
pub async fn wire(
    config: &Config,
    db: PgPool,
    redis_prefix: &str,
    mailer: Option<Arc<dyn Mailer>>,
) -> Result<AppState, BoxError> {
    let redis =
        redis_store::RedisStore::connect(&config.redis_url, redis_prefix, jwt::ACCESS_TTL_SECS)
            .await?;
    let mailer: Arc<dyn Mailer> = match (mailer, &config.smtp) {
        (Some(m), _) => m,
        (None, Some(smtp)) => Arc::new(mailer::SmtpMailer::new(smtp.clone())?),
        (None, None) => Arc::new(mailer::DisabledMailer),
    };
    let secret = config.jwt_secret.as_bytes();
    let users = Arc::new(pg_users::PgUserRepository(db.clone()));
    let keys = KeyDeriver::new(config.master_key.clone());
    let entries = EntryService {
        users: users.clone(),
        entries: Arc::new(pg_entries::PgEntryRepository(db.clone())),
        labels: Arc::new(pg_entries::PgLabelRepository(db.clone())),
        cipher: Arc::new(XChaChaCipher(keys.clone())),
        index: Arc::new(HmacBlindIndexer(keys)),
        cache: Arc::new(redis.clone()),
        events: Arc::new(redis.clone()),
    };
    let hub = realtime::Hub::start(&config.redis_url, format!("{redis_prefix}events:"))?;
    let auth = AuthService {
        users,
        hasher: Arc::new(password::Argon2Hasher::new(4)?),
        sessions: Arc::new(redis.clone()),
        tokens: Arc::new(jwt::JwtTokens::new(secret)?),
        captcha: Arc::new(captcha::AltchaCaptcha::new(secret)),
        mailer,
        public_url: config.public_url.clone(),
        allow_registration: config.allow_registration,
    };
    Ok(AppState {
        db,
        limiter: Arc::new(redis.clone()),
        redis,
        auth: Arc::new(auth),
        entries: Arc::new(entries),
        hub,
        trust_proxy: config.trust_proxy,
        secure_cookies: config.public_url.starts_with("https://"),
    })
}

/// Creates the `ADMIN_*` account when it does not exist yet. Safe to run on every start.
pub async fn seed_admin(config: &Config, state: &AppState) -> Result<(), BoxError> {
    let Some(seed) = &config.admin_seed else {
        tracing::info!("ADMIN_EMAIL/ADMIN_PASSWORD not set; skipping admin seed");
        return Ok(());
    };
    if state
        .auth
        .seed_admin(&seed.name, &seed.email, &seed.password)
        .await?
    {
        tracing::info!(email = %seed.email, "admin account created");
    } else {
        tracing::info!(email = %seed.email, "admin account already exists");
    }
    Ok(())
}

use base64::{Engine, engine::general_purpose::STANDARD};
use zeroize::Zeroizing;

use crate::infrastructure::mailer::{SmtpSettings, SmtpTls};

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("missing environment variable {0}")]
    Missing(&'static str),
    #[error("invalid {0}: {1}")]
    Invalid(&'static str, &'static str),
}

pub struct AdminSeed {
    pub name: String,
    pub email: String,
    pub password: Zeroizing<String>,
}

pub struct Config {
    pub port: u16,
    pub database_url: String,
    pub redis_url: String,
    pub master_key: Zeroizing<[u8; 32]>,
    pub jwt_secret: Zeroizing<String>,
    /// Base URL used in emails; `https://` also turns on the Secure cookie flag.
    pub public_url: String,
    /// Trust `CF-Connecting-IP` / `X-Forwarded-For` (only behind Cloudflare Tunnel / a proxy).
    pub trust_proxy: bool,
    pub allow_registration: bool,
    pub admin_seed: Option<AdminSeed>,
    pub smtp: Option<SmtpSettings>,
    /// Encrypted uploads live here (a volume in containers).
    pub media_dir: String,
    /// Built frontend (`frontend/dist`); unset = API only.
    pub static_dir: Option<std::path::PathBuf>,
}

fn opt(name: &'static str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.trim().is_empty())
}

fn var(name: &'static str) -> Result<String, ConfigError> {
    opt(name).ok_or(ConfigError::Missing(name))
}

fn flag(name: &'static str, default: bool) -> Result<bool, ConfigError> {
    match opt(name).as_deref().map(str::to_ascii_lowercase).as_deref() {
        None => Ok(default),
        Some("true" | "1" | "yes") => Ok(true),
        Some("false" | "0" | "no") => Ok(false),
        Some(_) => Err(ConfigError::Invalid(name, "expected true or false")),
    }
}

fn smtp_from_env() -> Result<Option<SmtpSettings>, ConfigError> {
    let Some(host) = opt("SMTP_HOST") else {
        return Ok(None);
    };
    let tls = match opt("SMTP_TLS").as_deref().unwrap_or("starttls") {
        "none" => SmtpTls::None,
        "starttls" => SmtpTls::StartTls,
        "tls" => SmtpTls::Tls,
        _ => {
            return Err(ConfigError::Invalid(
                "SMTP_TLS",
                "expected none, starttls or tls",
            ));
        }
    };
    let default_port = match tls {
        SmtpTls::None => 25,
        SmtpTls::StartTls => 587,
        SmtpTls::Tls => 465,
    };
    Ok(Some(SmtpSettings {
        host,
        port: match opt("SMTP_PORT") {
            Some(p) => p
                .parse()
                .map_err(|_| ConfigError::Invalid("SMTP_PORT", "not a port number"))?,
            None => default_port,
        },
        tls,
        username: opt("SMTP_USERNAME"),
        password: opt("SMTP_PASSWORD"),
        from: opt("SMTP_FROM").unwrap_or_else(|| "Satria Notes <no-reply@localhost>".into()),
    }))
}

/// Decodes the base64 `ENCRYPTION_MASTER_KEY` (32 bytes, e.g. `openssl rand -base64 32`).
pub fn parse_master_key(b64: &str) -> Result<Zeroizing<[u8; 32]>, ConfigError> {
    const NAME: &str = "ENCRYPTION_MASTER_KEY";
    let bytes = Zeroizing::new(
        STANDARD
            .decode(b64.trim())
            .map_err(|_| ConfigError::Invalid(NAME, "not base64"))?,
    );
    let key: [u8; 32] = bytes
        .as_slice()
        .try_into()
        .map_err(|_| ConfigError::Invalid(NAME, "must decode to exactly 32 bytes"))?;
    Ok(Zeroizing::new(key))
}

impl Config {
    pub fn from_env() -> Result<Self, ConfigError> {
        let port = match std::env::var("PORT") {
            Ok(p) => p
                .parse()
                .map_err(|_| ConfigError::Invalid("PORT", "not a port number"))?,
            Err(_) => 8080,
        };
        let jwt_secret = Zeroizing::new(var("JWT_SECRET")?);
        if jwt_secret.len() < 32 {
            return Err(ConfigError::Invalid(
                "JWT_SECRET",
                "use at least 32 characters",
            ));
        }
        let admin_seed = match (opt("ADMIN_EMAIL"), opt("ADMIN_PASSWORD")) {
            (Some(email), Some(password)) => Some(AdminSeed {
                name: opt("ADMIN_NAME").unwrap_or_else(|| "Admin".into()),
                email,
                password: Zeroizing::new(password),
            }),
            _ => None,
        };
        Ok(Self {
            port,
            database_url: var("DATABASE_URL")?,
            redis_url: var("REDIS_URL")?,
            master_key: parse_master_key(&var("ENCRYPTION_MASTER_KEY")?)?,
            jwt_secret,
            public_url: opt("PUBLIC_URL").unwrap_or_else(|| "http://localhost:8080".into()),
            trust_proxy: flag("TRUST_PROXY", false)?,
            allow_registration: flag("ALLOW_REGISTRATION", true)?,
            admin_seed,
            smtp: smtp_from_env()?,
            media_dir: opt("MEDIA_DIR").unwrap_or_else(|| "./data/media".into()),
            static_dir: opt("STATIC_DIR").map(Into::into),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn master_key_must_be_32_bytes() {
        assert!(parse_master_key(&STANDARD.encode([7u8; 32])).is_ok());
        assert!(matches!(
            parse_master_key(&STANDARD.encode([7u8; 16])),
            Err(ConfigError::Invalid(..))
        ));
        assert!(matches!(
            parse_master_key("not base64!"),
            Err(ConfigError::Invalid(..))
        ));
    }
}

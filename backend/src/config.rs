use base64::{Engine, engine::general_purpose::STANDARD};
use zeroize::Zeroizing;

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("missing environment variable {0}")]
    Missing(&'static str),
    #[error("invalid {0}: {1}")]
    Invalid(&'static str, &'static str),
}

pub struct Config {
    pub port: u16,
    pub database_url: String,
    pub master_key: Zeroizing<[u8; 32]>,
}

fn var(name: &'static str) -> Result<String, ConfigError> {
    std::env::var(name)
        .ok()
        .filter(|v| !v.trim().is_empty())
        .ok_or(ConfigError::Missing(name))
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
        Ok(Self {
            port,
            database_url: var("DATABASE_URL")?,
            master_key: parse_master_key(&var("ENCRYPTION_MASTER_KEY")?)?,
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

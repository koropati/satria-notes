use super::CryptoError;

/// Every use case returns this; presentation maps it to an HTTP problem response.
#[derive(Debug, thiserror::Error)]
pub enum DomainError {
    #[error("{0}")]
    Validation(String),
    #[error("invalid email or password")]
    InvalidCredentials,
    #[error("authentication required")]
    Unauthorized,
    #[error("{0}")]
    Forbidden(&'static str),
    #[error("account suspended")]
    Suspended,
    #[error("not found")]
    NotFound,
    #[error("{0}")]
    Conflict(&'static str),
    #[error("captcha verification failed")]
    Captcha,
    #[error("too many requests")]
    RateLimited { retry_after_secs: u64 },
    /// Details are logged, never sent to clients.
    #[error("internal error: {0}")]
    Internal(String),
}

impl DomainError {
    pub fn internal(e: impl std::fmt::Display) -> Self {
        Self::Internal(e.to_string())
    }
}

impl From<CryptoError> for DomainError {
    fn from(e: CryptoError) -> Self {
        Self::internal(e)
    }
}

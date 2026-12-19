use jsonwebtoken::{Algorithm, DecodingKey, EncodingKey, Header, Validation, decode, encode};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::domain::auth::{AccessTokens, Claims};
use crate::domain::{DomainError, Role, User};

pub const ACCESS_TTL_SECS: u64 = 10 * 60;

/// HS256 only: the algorithm is pinned on verification, so `alg: none`/RS-HS confusion fails.
pub struct JwtTokens {
    enc: EncodingKey,
    dec: DecodingKey,
    validation: Validation,
}

#[derive(serde::Serialize, serde::Deserialize)]
struct Wire {
    sub: Uuid,
    role: String,
    sid: Uuid,
    iat: i64,
    exp: i64,
}

impl JwtTokens {
    pub fn new(secret: &[u8]) -> Result<Self, DomainError> {
        let mut validation = Validation::new(Algorithm::HS256);
        validation.leeway = 5;
        validation.set_required_spec_claims(&["exp", "sub", "iat"]);
        Ok(Self {
            enc: EncodingKey::from_secret(secret).map_err(DomainError::internal)?,
            dec: DecodingKey::from_secret(secret).map_err(DomainError::internal)?,
            validation,
        })
    }
}

impl AccessTokens for JwtTokens {
    fn issue(&self, user: &User, session: Uuid) -> Result<String, DomainError> {
        let iat = OffsetDateTime::now_utc().unix_timestamp();
        let wire = Wire {
            sub: user.id,
            role: user.role.as_str().into(),
            sid: session,
            iat,
            exp: iat + ACCESS_TTL_SECS as i64,
        };
        encode(&Header::new(Algorithm::HS256), &wire, &self.enc).map_err(DomainError::internal)
    }

    fn verify(&self, token: &str) -> Option<Claims> {
        let w = decode::<Wire>(token, &self.dec, &self.validation)
            .ok()?
            .claims;
        Some(Claims {
            user_id: w.sub,
            role: Role::parse(&w.role)?,
            session: w.sid,
            issued_at: w.iat,
        })
    }

    fn ttl_secs(&self) -> u64 {
        ACCESS_TTL_SECS
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::UserStatus;

    fn user() -> User {
        User {
            id: Uuid::now_v7(),
            email: "a@x.com".into(),
            name: "A".into(),
            password_hash: String::new(),
            role: Role::Admin,
            status: UserStatus::Active,
            kdf: crate::domain::KdfParams::with_salt(vec![0; 16]),
            keys: None,
            avatar_version: None,
            created_at: OffsetDateTime::now_utc(),
            last_login_at: None,
        }
    }

    #[test]
    fn round_trip_and_rejections() {
        let t = JwtTokens::new(b"secret-a").unwrap();
        let u = user();
        let sid = Uuid::now_v7();
        let token = t.issue(&u, sid).unwrap();
        let c = t.verify(&token).unwrap();
        assert_eq!((c.user_id, c.role, c.session), (u.id, Role::Admin, sid));

        assert!(
            JwtTokens::new(b"secret-b")
                .unwrap()
                .verify(&token)
                .is_none(),
            "wrong key"
        );
        let mut parts: Vec<&str> = token.split('.').collect();
        // {"alg":"none","typ":"JWT"}
        parts[0] = "eyJhbGciOiJub25lIiwidHlwIjoiSldUIn0";
        assert!(t.verify(&parts.join(".")).is_none(), "alg=none rejected");

        let expired = Wire {
            sub: u.id,
            role: "admin".into(),
            sid,
            iat: 0,
            exp: 60,
        };
        let old = encode(&Header::new(Algorithm::HS256), &expired, &t.enc).unwrap();
        assert!(t.verify(&old).is_none(), "expired");
    }
}

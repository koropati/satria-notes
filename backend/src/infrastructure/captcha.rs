//! ALTCHA proof-of-work (v2 protocol, PBKDF2/SHA-256) — compatible with the `altcha` 3.x widget.
use altcha::{CreateChallengeOptions, Payload, VerifySolutionOptions};
use base64::{Engine, engine::general_purpose::STANDARD};
use time::OffsetDateTime;

use crate::domain::DomainError;
use crate::domain::auth::Captcha;

/// PBKDF2 iterations per attempt × expected attempts ≈ 1–3 s in a browser worker.
const COST: u32 = 1_000;
const COUNTER: std::ops::RangeInclusive<u32> = 2_000..=6_000;
const EXPIRES_SECS: i64 = 10 * 60;

pub struct AltchaCaptcha {
    challenge_secret: String,
    key_secret: String,
}

impl AltchaCaptcha {
    /// Both HMAC secrets are derived from one server secret with distinct labels.
    pub fn new(server_secret: &[u8]) -> Self {
        use hmac::{Hmac, KeyInit, Mac};
        let derive = |label: &[u8]| {
            let Ok(mut mac) = Hmac::<sha2::Sha256>::new_from_slice(server_secret) else {
                unreachable!("HMAC accepts keys of any length");
            };
            mac.update(label);
            hex::encode(mac.finalize().into_bytes())
        };
        Self {
            challenge_secret: derive(b"altcha/challenge"),
            key_secret: derive(b"altcha/key"),
        }
    }
}

impl Captcha for AltchaCaptcha {
    fn challenge(&self) -> Result<serde_json::Value, DomainError> {
        let challenge = altcha::create_challenge(CreateChallengeOptions {
            algorithm: "PBKDF2/SHA-256".into(),
            cost: COST,
            counter: Some(rand::random_range(COUNTER)),
            expires_at: Some(OffsetDateTime::now_utc().unix_timestamp() + EXPIRES_SECS),
            hmac_signature_secret: Some(self.challenge_secret.clone()),
            hmac_key_signature_secret: Some(self.key_secret.clone()),
            ..Default::default()
        })
        .map_err(DomainError::internal)?;
        serde_json::to_value(challenge).map_err(DomainError::internal)
    }

    fn verify(&self, payload: &str) -> Option<String> {
        let bytes = STANDARD.decode(payload.trim()).ok()?;
        let p: Payload = serde_json::from_slice(&bytes).ok()?;
        let result = altcha::verify_solution(VerifySolutionOptions {
            hmac_key_signature_secret: Some(self.key_secret.clone()),
            ..VerifySolutionOptions::new(&p.challenge, &p.solution, self.challenge_secret.clone())
        })
        .ok()?;
        result
            .verified
            .then(|| p.challenge.parameters.nonce.clone())
    }
}

/// Solves a challenge the way the browser widget does. Used by tests and API clients.
pub fn solve(challenge: &serde_json::Value) -> Option<String> {
    let challenge: altcha::Challenge = serde_json::from_value(challenge.clone()).ok()?;
    let solution = altcha::solve_challenge(altcha::SolveChallengeOptions::new(&challenge))
        .ok()
        .flatten()?;
    let payload = serde_json::to_vec(&Payload {
        challenge,
        solution,
    })
    .ok()?;
    Some(STANDARD.encode(payload))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn solve_and_verify() {
        let c = AltchaCaptcha::new(b"server-secret");
        let challenge = c.challenge().unwrap();
        let payload = solve(&challenge).unwrap();
        let nonce = challenge["parameters"]["nonce"].as_str().unwrap();
        assert_eq!(c.verify(&payload).as_deref(), Some(nonce));

        assert!(
            AltchaCaptcha::new(b"other").verify(&payload).is_none(),
            "other server key"
        );
        assert!(c.verify("garbage").is_none());

        // Tampering with signed parameters after solving (e.g. extending expiry) is rejected.
        let mut p: serde_json::Value =
            serde_json::from_slice(&STANDARD.decode(&payload).unwrap()).unwrap();
        p["challenge"]["parameters"]["expiresAt"] = (i64::MAX / 2).into();
        let forged = STANDARD.encode(p.to_string());
        assert!(c.verify(&forged).is_none());
    }
}

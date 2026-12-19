//! Web Push sender: RFC 8291 message encryption (aes128gcm, RFC 8188) and RFC 8292 VAPID.
//! Only push services on the allowlist are ever contacted, so a subscription cannot point the
//! server at an arbitrary URL.
use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes128Gcm, Nonce};
use async_trait::async_trait;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use hkdf::Hkdf;
use jsonwebtoken::{Algorithm, EncodingKey, Header};
use p256::elliptic_curve::sec1::ToSec1Point;
use p256::pkcs8::EncodePrivateKey;
use p256::{PublicKey, SecretKey};
use sha2::Sha256;

use crate::domain::DomainError;
use crate::domain::push::{PushOutcome, PushSender, PushSubscription};

const RECORD_SIZE: u32 = 4096;

/// Hosts of the browsers' push services (Chrome/Edge/Opera, Firefox, Safari, legacy Edge).
pub fn allowed_endpoint(endpoint: &str) -> bool {
    let Ok(url) = reqwest::Url::parse(endpoint) else {
        return false;
    };
    let Some(host) = url.host_str() else {
        return false;
    };
    url.scheme() == "https"
        && url.port().is_none()
        && url.username().is_empty()
        && (host == "fcm.googleapis.com"
            || host == "updates.push.services.mozilla.com"
            || host == "web.push.apple.com"
            || host.ends_with(".push.apple.com")
            || host.ends_with(".notify.windows.com"))
}

fn crypto_err(what: &str) -> DomainError {
    DomainError::internal(format!("web push: {what}"))
}

/// `salt ‖ rs ‖ idlen ‖ keyid(as_public) ‖ ciphertext` for a single record.
pub fn encrypt(
    ua_public: &[u8],
    auth_secret: &[u8],
    payload: &[u8],
    as_secret: &SecretKey,
    salt: [u8; 16],
) -> Result<Vec<u8>, DomainError> {
    let ua = PublicKey::from_sec1_bytes(ua_public).map_err(|_| crypto_err("bad p256dh"))?;
    let as_public = as_secret.public_key().to_sec1_point(false);
    let shared = p256::ecdh::diffie_hellman(as_secret.to_nonzero_scalar(), ua.as_affine());

    let mut info = b"WebPush: info\0".to_vec();
    info.extend_from_slice(ua_public);
    info.extend_from_slice(as_public.as_bytes());
    let mut ikm = [0u8; 32];
    Hkdf::<Sha256>::new(Some(auth_secret), shared.raw_secret_bytes())
        .expand(&info, &mut ikm)
        .map_err(|_| crypto_err("hkdf"))?;
    let prk = Hkdf::<Sha256>::new(Some(&salt), &ikm);
    let (mut cek, mut nonce) = ([0u8; 16], [0u8; 12]);
    prk.expand(b"Content-Encoding: aes128gcm\0", &mut cek)
        .and_then(|_| prk.expand(b"Content-Encoding: nonce\0", &mut nonce))
        .map_err(|_| crypto_err("hkdf"))?;

    let mut plain = payload.to_vec();
    plain.push(2); // last-record delimiter
    if plain.len() + 16 > RECORD_SIZE as usize - 86 {
        return Err(crypto_err("payload too large"));
    }
    let ct = Aes128Gcm::new(&cek.into())
        .encrypt(&Nonce::from(nonce), plain.as_slice())
        .map_err(|_| crypto_err("aes-gcm"))?;

    let mut out = Vec::with_capacity(86 + ct.len());
    out.extend_from_slice(&salt);
    out.extend_from_slice(&RECORD_SIZE.to_be_bytes());
    out.push(as_public.len() as u8);
    out.extend_from_slice(as_public.as_bytes());
    out.extend_from_slice(&ct);
    Ok(out)
}

/// Fresh sender key per message (RFC 8291). A random 32-byte string is a valid scalar except
/// with negligible probability; retry in that case.
fn ephemeral() -> SecretKey {
    loop {
        if let Ok(k) = SecretKey::from_slice(&rand::random::<[u8; 32]>()) {
            return k;
        }
    }
}

pub struct WebPushSender {
    vapid: SecretKey,
    vapid_der: Vec<u8>,
    /// `sub` claim: a contact for the push service operator (https URL or mailto:).
    contact: String,
    http: reqwest::Client,
}

impl WebPushSender {
    /// `seed`: 32 bytes derived from the server secret, so the key survives restarts.
    pub fn new(seed: &[u8], contact: String) -> Result<Self, DomainError> {
        let vapid = SecretKey::from_slice(seed).map_err(|_| crypto_err("bad vapid seed"))?;
        let vapid_der = vapid
            .to_pkcs8_der()
            .map_err(|_| crypto_err("vapid der"))?
            .as_bytes()
            .to_vec();
        let http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
            .timeout(std::time::Duration::from_secs(10))
            .build()
            .map_err(|e| DomainError::internal(e.to_string()))?;
        Ok(Self {
            vapid,
            vapid_der,
            contact,
            http,
        })
    }

    fn vapid_jwt(&self, endpoint: &reqwest::Url) -> Result<String, DomainError> {
        let aud = endpoint.origin().ascii_serialization();
        let exp = time::OffsetDateTime::now_utc().unix_timestamp() + 12 * 3600;
        jsonwebtoken::encode(
            &Header::new(Algorithm::ES256),
            &serde_json::json!({ "aud": aud, "exp": exp, "sub": self.contact }),
            &EncodingKey::from_ec_der(&self.vapid_der),
        )
        .map_err(|_| crypto_err("vapid jwt"))
    }
}

#[async_trait]
impl PushSender for WebPushSender {
    fn public_key(&self) -> Vec<u8> {
        self.vapid
            .public_key()
            .to_sec1_point(false)
            .as_bytes()
            .to_vec()
    }

    async fn send(
        &self,
        sub: &PushSubscription,
        payload: &[u8],
    ) -> Result<PushOutcome, DomainError> {
        if !allowed_endpoint(&sub.endpoint) {
            return Ok(PushOutcome::Gone);
        }
        let url = reqwest::Url::parse(&sub.endpoint).map_err(|_| crypto_err("endpoint"))?;
        let eph = ephemeral();
        let body = encrypt(&sub.p256dh, &sub.auth, payload, &eph, rand::random())?;
        let auth = format!(
            "vapid t={}, k={}",
            self.vapid_jwt(&url)?,
            URL_SAFE_NO_PAD.encode(self.public_key())
        );
        let res = self
            .http
            .post(url)
            .header("Authorization", auth)
            .header("Content-Encoding", "aes128gcm")
            .header("Content-Type", "application/octet-stream")
            .header("TTL", "86400")
            .header("Urgency", "high")
            .body(body)
            .send()
            .await
            .map_err(|e| DomainError::internal(format!("push send: {}", e.without_url())))?;
        match res.status().as_u16() {
            200..=299 => Ok(PushOutcome::Sent),
            404 | 410 => Ok(PushOutcome::Gone),
            s => Err(DomainError::internal(format!("push service answered {s}"))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// RFC 8291 section 5 test vector.
    #[test]
    fn rfc8291_vector() {
        let d = |s: &str| URL_SAFE_NO_PAD.decode(s).unwrap();
        let as_secret =
            SecretKey::from_slice(&d("yfWPiYE-n46HLnH0KqZOF1fJJU3MYrct3AELtAQ-oRw")).unwrap();
        let ua_public = d(
            "BCVxsr7N_eNgVRqvHtD0zTZsEc6-VV-JvLexhqUzORcxaOzi6-AYWXvTBHm4bjyPjs7Vd8pZGH6SRpkNtoIAiw4",
        );
        let auth = d("BTBZMqHH6r4Tts7J_aSIgg");
        let salt: [u8; 16] = d("DGv6ra1nlYgDCS1FRnbzlw").try_into().unwrap();
        let out = encrypt(
            &ua_public,
            &auth,
            b"When I grow up, I want to be a watermelon",
            &as_secret,
            salt,
        )
        .unwrap();
        assert_eq!(
            URL_SAFE_NO_PAD.encode(out),
            "DGv6ra1nlYgDCS1FRnbzlwAAEABBBP4z9KsN6nGRTbVYI_c7VJSPQTBtkgcy27mlmlMoZIIgDll6e3vCYLocInmYWAmS6TlzAC8wEqKK6PBru3jl7A_yl95bQpu6cVPTpK4Mqgkf1CXztLVBSt2Ks3oZwbuwXPXLWyouBWLVWGNWQexSgSxsj_Qulcy4a-fN"
        );
    }

    #[test]
    fn only_push_services_are_allowed() {
        assert!(allowed_endpoint("https://fcm.googleapis.com/fcm/send/abc"));
        assert!(allowed_endpoint("https://web.push.apple.com/QG"));
        assert!(allowed_endpoint(
            "https://updates.push.services.mozilla.com/wpush/v2/x"
        ));
        assert!(!allowed_endpoint("http://fcm.googleapis.com/x"));
        assert!(!allowed_endpoint("https://fcm.googleapis.com:8443/x"));
        assert!(!allowed_endpoint("https://evil.com/fcm.googleapis.com"));
        assert!(!allowed_endpoint("https://fcm.googleapis.com.evil.com/x"));
        assert!(!allowed_endpoint("https://169.254.169.254/latest"));
    }
}

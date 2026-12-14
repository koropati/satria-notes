use std::collections::BTreeSet;

use chacha20poly1305::{
    XChaCha20Poly1305, XNonce,
    aead::{Aead, KeyInit, Payload},
};
use hkdf::Hkdf;
use hmac::{Hmac, Mac};
use sha2::Sha256;
use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};
use zeroize::Zeroizing;

use crate::domain::{BlindIndexer, BlindToken, Cipher, CryptoError};

/// Ciphertext layout: `VERSION ‖ nonce(24) ‖ ciphertext ‖ tag(16)`.
/// The version byte leaves room for master-key rotation without a schema change.
const VERSION: u8 = 1;
const NONCE_LEN: usize = 24;
const TAG_LEN: usize = 16;
const INFO_ENC: &[u8] = b"notes/v1/enc";
const INFO_BIDX: &[u8] = b"notes/v1/bidx";
const MIN_PREFIX: usize = 3;
const MAX_PREFIX: usize = 12;
// ponytail: caps index rows per document; a huge note stays searchable by its first ~2k distinct tokens.
const MAX_DOC_TOKENS: usize = 2048;

/// Shared by the cipher and the blind indexer: one master key, per-user/per-purpose subkeys.
#[derive(Clone)]
pub struct KeyDeriver {
    master: Zeroizing<[u8; 32]>,
}

impl KeyDeriver {
    pub fn new(master: Zeroizing<[u8; 32]>) -> Self {
        Self { master }
    }

    fn derive(&self, user_salt: &[u8], info: &[u8]) -> Zeroizing<[u8; 32]> {
        let mut okm = Zeroizing::new([0u8; 32]);
        // 32 bytes is far below HKDF-SHA256's 255*32 output limit, so expand cannot fail.
        if Hkdf::<Sha256>::new(Some(user_salt), self.master.as_slice())
            .expand(info, okm.as_mut_slice())
            .is_err()
        {
            unreachable!("HKDF output length is a valid constant");
        }
        okm
    }
}

pub struct XChaChaCipher(pub KeyDeriver);

impl XChaChaCipher {
    fn cipher(&self, user_salt: &[u8]) -> Result<XChaCha20Poly1305, CryptoError> {
        let key = self.0.derive(user_salt, INFO_ENC);
        XChaCha20Poly1305::new_from_slice(key.as_slice()).map_err(|_| CryptoError::Encrypt)
    }
}

impl Cipher for XChaChaCipher {
    fn encrypt(
        &self,
        user_salt: &[u8],
        aad: &[u8],
        plaintext: &[u8],
    ) -> Result<Vec<u8>, CryptoError> {
        let nonce_bytes: [u8; NONCE_LEN] = rand::random();
        let ct = self
            .cipher(user_salt)?
            .encrypt(
                &XNonce::from(nonce_bytes),
                Payload {
                    msg: plaintext,
                    aad,
                },
            )
            .map_err(|_| CryptoError::Encrypt)?;
        let mut out = Vec::with_capacity(1 + NONCE_LEN + ct.len());
        out.push(VERSION);
        out.extend_from_slice(&nonce_bytes);
        out.extend_from_slice(&ct);
        Ok(out)
    }

    fn decrypt(
        &self,
        user_salt: &[u8],
        aad: &[u8],
        ciphertext: &[u8],
    ) -> Result<Vec<u8>, CryptoError> {
        if ciphertext.len() < 1 + NONCE_LEN + TAG_LEN || ciphertext[0] != VERSION {
            return Err(CryptoError::Decrypt);
        }
        let (nonce, ct) = ciphertext[1..].split_at(NONCE_LEN);
        let nonce: [u8; NONCE_LEN] = nonce.try_into().map_err(|_| CryptoError::Decrypt)?;
        self.cipher(user_salt)
            .map_err(|_| CryptoError::Decrypt)?
            .decrypt(&XNonce::from(nonce), Payload { msg: ct, aad })
            .map_err(|_| CryptoError::Decrypt)
    }
}

pub struct HmacBlindIndexer(pub KeyDeriver);

/// NFKD → drop combining marks (diacritics) → lowercase → split on anything not alphanumeric.
pub fn normalize_words(text: &str) -> Vec<String> {
    let folded: String = text
        .nfkd()
        .filter(|c| !is_combining_mark(*c))
        .flat_map(char::to_lowercase)
        .collect();
    folded
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_owned)
        .collect()
}

/// First `n` chars of `word` (char-boundary safe).
fn prefix(word: &str, n: usize) -> &str {
    word.char_indices().nth(n).map_or(word, |(i, _)| &word[..i])
}

impl HmacBlindIndexer {
    fn mac(&self, user_salt: &[u8], domain: &[u8], value: &str) -> BlindToken {
        let key = self.0.derive(user_salt, INFO_BIDX);
        let Ok(mut mac) = Hmac::<Sha256>::new_from_slice(key.as_slice()) else {
            unreachable!("HMAC accepts keys of any length");
        };
        mac.update(domain);
        mac.update(value.as_bytes());
        let full = mac.finalize().into_bytes();
        let mut token = [0u8; 16];
        token.copy_from_slice(&full[..16]);
        token
    }
}

impl BlindIndexer for HmacBlindIndexer {
    fn document_tokens(&self, user_salt: &[u8], text: &str) -> Vec<BlindToken> {
        let mut terms = BTreeSet::new();
        for word in normalize_words(text) {
            let len = word.chars().count();
            if len < MIN_PREFIX {
                terms.insert(word);
                continue;
            }
            for n in MIN_PREFIX..=len.min(MAX_PREFIX) {
                terms.insert(prefix(&word, n).to_owned());
            }
            if terms.len() >= MAX_DOC_TOKENS {
                break;
            }
        }
        terms
            .iter()
            .take(MAX_DOC_TOKENS)
            .map(|t| self.mac(user_salt, b"w:", t))
            .collect()
    }

    fn query_tokens(&self, user_salt: &[u8], query: &str) -> Vec<BlindToken> {
        let terms: BTreeSet<String> = normalize_words(query)
            .into_iter()
            .map(|w| prefix(&w, MAX_PREFIX).to_owned())
            .collect();
        terms
            .iter()
            .map(|t| self.mac(user_salt, b"w:", t))
            .collect()
    }

    fn exact_token(&self, user_salt: &[u8], value: &str) -> BlindToken {
        let joined = normalize_words(value).join(" ");
        self.mac(user_salt, b"x:", &joined)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn deriver(byte: u8) -> KeyDeriver {
        KeyDeriver::new(Zeroizing::new([byte; 32]))
    }
    const ALICE: &[u8] = b"alice-salt-0123456789abcdef01234";
    const BOB: &[u8] = b"bob-salt-0123456789abcdef0123456";

    #[test]
    fn cipher_round_trip_and_fresh_nonce() {
        let c = XChaChaCipher(deriver(1));
        let a = c.encrypt(ALICE, b"entries:title:1", b"Dear diary").unwrap();
        let b = c.encrypt(ALICE, b"entries:title:1", b"Dear diary").unwrap();
        assert_ne!(a, b, "same plaintext must not produce same ciphertext");
        assert_eq!(a[0], VERSION);
        assert_eq!(a.len(), 1 + NONCE_LEN + b"Dear diary".len() + TAG_LEN);
        assert_eq!(
            c.decrypt(ALICE, b"entries:title:1", &a).unwrap(),
            b"Dear diary"
        );
        assert_eq!(
            c.decrypt(ALICE, b"entries:title:1", &[]).unwrap_err(),
            CryptoError::Decrypt
        );
        assert_eq!(
            c.decrypt(ALICE, b"e", &c.encrypt(ALICE, b"e", b"").unwrap())
                .unwrap(),
            b""
        );
    }

    #[test]
    fn cipher_rejects_tamper_wrong_aad_wrong_user_wrong_master() {
        let c = XChaChaCipher(deriver(1));
        let ct = c.encrypt(ALICE, b"entries:body:1", b"secret").unwrap();

        let mut tampered = ct.clone();
        let last = tampered.len() - 1;
        tampered[last] ^= 1;
        assert!(c.decrypt(ALICE, b"entries:body:1", &tampered).is_err());

        let mut bad_version = ct.clone();
        bad_version[0] = 2;
        assert!(c.decrypt(ALICE, b"entries:body:1", &bad_version).is_err());

        assert!(
            c.decrypt(ALICE, b"entries:body:2", &ct).is_err(),
            "row swap"
        );
        assert!(
            c.decrypt(ALICE, b"entries:title:1", &ct).is_err(),
            "column swap"
        );
        assert!(
            c.decrypt(BOB, b"entries:body:1", &ct).is_err(),
            "other user"
        );
        assert!(
            XChaChaCipher(deriver(2))
                .decrypt(ALICE, b"entries:body:1", &ct)
                .is_err(),
            "other master key"
        );
    }

    #[test]
    fn normalization_folds_case_diacritics_and_punctuation() {
        let words = normalize_words("Café, DÉJÀ-vu! ﬁle 2026");
        assert_eq!(words, ["cafe", "deja", "vu", "file", "2026"]);
    }

    #[test]
    fn prefix_search_matches_and_respects_users() {
        let idx = HmacBlindIndexer(deriver(1));
        let doc = idx.document_tokens(ALICE, "Meeting notes: Rencana liburan ke Bali");
        let matches = |q: &str| idx.query_tokens(ALICE, q).iter().all(|t| doc.contains(t));

        assert!(matches("meet"));
        assert!(matches("MEETING bali"));
        assert!(matches("libur"), "Indonesian prefix");
        assert!(matches("rencána"), "diacritics ignored in query");
        assert!(!matches("meetings"));
        assert!(!matches("bali jakarta"), "AND semantics");
        assert!(
            !idx.query_tokens(BOB, "meet")
                .iter()
                .all(|t| doc.contains(t))
        );
        assert!(idx.query_tokens(ALICE, "  ,, ").is_empty());
    }

    #[test]
    fn long_words_and_short_words() {
        let idx = HmacBlindIndexer(deriver(1));
        let doc = idx.document_tokens(ALICE, "internationalization AI go");
        for q in ["internationalization", "internationalisation", "AI", "go"] {
            // Query words are cut to MAX_PREFIX chars: long words match on their first 12 chars.
            assert!(
                idx.query_tokens(ALICE, q).iter().all(|t| doc.contains(t)),
                "{q}"
            );
        }
        assert!(!idx.query_tokens(ALICE, "a").iter().all(|t| doc.contains(t)));
        // "internationalization": prefixes 3..=12 → 10 tokens; "ai", "go" → 1 each.
        assert_eq!(doc.len(), 12);
    }

    #[test]
    fn doc_tokens_are_capped() {
        let idx = HmacBlindIndexer(deriver(1));
        let text: String = (0..5000).map(|i| format!("w{i:05}x ")).collect();
        assert_eq!(idx.document_tokens(ALICE, &text).len(), MAX_DOC_TOKENS);
    }

    #[test]
    fn exact_token_is_insensitive_and_separate_from_word_tokens() {
        let idx = HmacBlindIndexer(deriver(1));
        assert_eq!(
            idx.exact_token(ALICE, "Résumé  Work"),
            idx.exact_token(ALICE, "resume work")
        );
        assert_ne!(idx.exact_token(ALICE, "work"), idx.exact_token(BOB, "work"));
        assert!(
            !idx.document_tokens(ALICE, "work")
                .contains(&idx.exact_token(ALICE, "work"))
        );
    }
}

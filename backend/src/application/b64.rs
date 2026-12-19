//! Binary fields (ciphertext, wrapped keys, search tokens) travel as standard base64 in JSON.
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::{Deserialize, Deserializer, Serializer, de::Error};

pub fn serialize<S: Serializer>(bytes: &[u8], s: S) -> Result<S::Ok, S::Error> {
    s.serialize_str(&STANDARD.encode(bytes))
}

pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<u8>, D::Error> {
    STANDARD
        .decode(String::deserialize(d)?)
        .map_err(|_| D::Error::custom("invalid base64"))
}

pub mod option {
    use super::*;

    pub fn serialize<S: Serializer>(bytes: &Option<Vec<u8>>, s: S) -> Result<S::Ok, S::Error> {
        match bytes {
            Some(b) => s.serialize_some(&STANDARD.encode(b)),
            None => s.serialize_none(),
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Vec<u8>>, D::Error> {
        Option::<String>::deserialize(d)?
            .map(|v| {
                STANDARD
                    .decode(v)
                    .map_err(|_| D::Error::custom("invalid base64"))
            })
            .transpose()
    }
}

pub mod list {
    use super::*;

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<Vec<u8>>, D::Error> {
        Vec::<String>::deserialize(d)?
            .into_iter()
            .map(|v| {
                STANDARD
                    .decode(v)
                    .map_err(|_| D::Error::custom("invalid base64"))
            })
            .collect()
    }

    pub mod option {
        use super::*;

        pub fn deserialize<'de, D: Deserializer<'de>>(
            d: D,
        ) -> Result<Option<Vec<Vec<u8>>>, D::Error> {
            Option::<Vec<String>>::deserialize(d)?
                .map(|vs| {
                    vs.into_iter()
                        .map(|v| {
                            STANDARD
                                .decode(v)
                                .map_err(|_| D::Error::custom("invalid base64"))
                        })
                        .collect()
                })
                .transpose()
        }
    }
}

/// Unpadded base64url, as browsers emit in `PushSubscription.toJSON()`.
pub mod url {
    use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
    use serde::{Deserialize, Deserializer, de::Error};

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<u8>, D::Error> {
        URL_SAFE_NO_PAD
            .decode(String::deserialize(d)?.trim_end_matches('='))
            .map_err(|_| D::Error::custom("invalid base64url"))
    }
}

//! Encrypts the secrets kept in the database.

use anyhow::{Result, anyhow, bail};
use ring::{
    aead::{AES_256_GCM, Aad, LessSafeKey, NONCE_LEN, Nonce, UnboundKey},
    digest,
};

const PLAIN: u8 = 0;
const SEALED: u8 = 1;

/// Uses `METERHOUSE_SECRET`. Without one, secrets are stored as they are.
pub struct Seal(Option<LessSafeKey>);

impl Seal {
    pub fn new(secret: Option<&str>) -> Self {
        Self(secret.map(|s| {
            let key = digest::digest(&digest::SHA256, s.as_bytes());
            LessSafeKey::new(UnboundKey::new(&AES_256_GCM, key.as_ref()).expect("SHA-256 fits AES-256"))
        }))
    }

    pub fn close(&self, text: &str) -> Vec<u8> {
        let Some(key) = &self.0 else { return [&[PLAIN], text.as_bytes()].concat() };
        let nonce: [u8; NONCE_LEN] = rand::random();
        let mut data = text.as_bytes().to_vec();
        key.seal_in_place_append_tag(Nonce::assume_unique_for_key(nonce), Aad::empty(), &mut data)
            .expect("secrets are short");
        [&[SEALED], &nonce[..], &data].concat()
    }

    pub fn open(&self, data: &[u8]) -> Result<String> {
        let text = match (data.split_first(), &self.0) {
            (Some((&PLAIN, text)), _) => text.to_vec(),
            (Some((&SEALED, rest)), Some(key)) if rest.len() > NONCE_LEN => {
                let (nonce, sealed) = rest.split_at(NONCE_LEN);
                let mut sealed = sealed.to_vec();
                let text = key
                    .open_in_place(Nonce::assume_unique_for_key(nonce.try_into()?), Aad::empty(), &mut sealed)
                    .map_err(|_| anyhow!("a saved secret was encrypted with another METERHOUSE_SECRET"))?;
                text.to_vec()
            }
            (Some((&SEALED, _)), None) => bail!("METERHOUSE_SECRET is missing, so saved secrets cannot be read"),
            _ => bail!("a saved secret is damaged"),
        };
        Ok(String::from_utf8(text)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secrets_need_the_right_key() {
        let (a, b, none) = (Seal::new(Some("a")), Seal::new(Some("b")), Seal::new(None));
        let sealed = a.close("sk-1");
        assert_eq!(a.open(&sealed).unwrap(), "sk-1");
        assert!(b.open(&sealed).is_err() && none.open(&sealed).is_err());
        assert!(!sealed.windows(4).any(|w| w == b"sk-1"));
        assert_eq!(a.open(&none.close("sk-1")).unwrap(), "sk-1", "setting a secret later keeps old values readable");
    }
}

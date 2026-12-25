//! Hashing and field encryption used by the router. See `docs/router-api.md`.

use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes256Gcm, Nonce};
use anyhow::{Context, Result, anyhow};
use base64::{Engine, engine::general_purpose::STANDARD as B64};
use rand::RngCore;
use rand::rngs::OsRng;
use rsa::pkcs8::DecodePublicKey;
use rsa::{Pkcs1v15Encrypt, RsaPublicKey};
use sha2::{Digest, Sha256};

const IV_LEN: usize = 12;
const TAG_LEN: usize = 16;

/// SHA-256 as uppercase hex, the only form the router accepts.
fn sha256_upper(input: &str) -> String {
    hex::encode_upper(Sha256::digest(input.as_bytes()))
}

pub fn login_hash(password: &str, ld: &str) -> String {
    sha256_upper(&(sha256_upper(password) + ld))
}

/// The `AD` token that every write except LOGIN needs.
pub fn write_token(inner_version: &str, cr_version: &str, rd: &str) -> String {
    let versions = sha256_upper(&format!("{inner_version}{cr_version}"));
    sha256_upper(&(versions + rd))
}

/// AES key shared with the router for one login session.
pub struct FieldCipher {
    key: [u8; 32],
}

impl FieldCipher {
    pub fn generate() -> Self {
        let mut key = [0u8; 32];
        OsRng.fill_bytes(&mut key);
        Self { key }
    }

    #[cfg(test)]
    pub fn from_key(key: [u8; 32]) -> Self {
        Self { key }
    }

    /// The key as the router expects it: hex text, RSA-encrypted, then Base64.
    pub fn wrap_for(&self, certificate: &str) -> Result<String> {
        let body: String = certificate
            .replace("-----BEGIN PUBLIC KEY-----", "")
            .replace("-----END PUBLIC KEY-----", "")
            .split_whitespace()
            .collect();
        let der = B64
            .decode(body)
            .context("router public key is not Base64")?;
        let public = RsaPublicKey::from_public_key_der(&der).context("invalid router key")?;
        let hex_key = hex::encode(self.key);
        let wrapped = public.encrypt(&mut OsRng, Pkcs1v15Encrypt, hex_key.as_bytes())?;
        Ok(B64.encode(wrapped))
    }

    /// Encrypts to `base64(iv || tag || ciphertext)`.
    fn encrypt(&self, plain: &str) -> Result<String> {
        let mut iv = [0u8; IV_LEN];
        OsRng.fill_bytes(&mut iv);
        // The crate puts the tag last; the router wants it first.
        let sealed = Aes256Gcm::new(&self.key.into())
            .encrypt(Nonce::from_slice(&iv), plain.as_bytes())
            .map_err(|_| anyhow!("could not encrypt field"))?;
        let (ciphertext, tag) = sealed.split_at(sealed.len() - TAG_LEN);
        Ok(B64.encode([&iv[..], tag, ciphertext].concat()))
    }

    fn decrypt(&self, value: &str) -> Result<String> {
        let raw = B64.decode(value).context("encrypted field is not Base64")?;
        if raw.len() < IV_LEN + TAG_LEN {
            return Err(anyhow!("encrypted field is too short"));
        }
        let (iv, rest) = raw.split_at(IV_LEN);
        let (tag, ciphertext) = rest.split_at(TAG_LEN);
        let plain = Aes256Gcm::new(&self.key.into())
            .decrypt(Nonce::from_slice(iv), [ciphertext, tag].concat().as_slice())
            .map_err(|_| anyhow!("could not decrypt field"))?;
        Ok(String::from_utf8(plain)?)
    }

    /// Wi-Fi passwords are Base64 inside the encryption.
    pub fn encrypt_b64(&self, plain: &str) -> Result<String> {
        self.encrypt(&B64.encode(plain))
    }

    pub fn decrypt_b64(&self, value: &str) -> Result<String> {
        Ok(String::from_utf8(B64.decode(self.decrypt(value)?)?)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hashes_are_uppercase_hex() {
        assert_eq!(
            sha256_upper("abc"),
            "BA7816BF8F01CFEA414140DE5DAE2223B00361A396177A9CB410FF61F20015AD"
        );
    }

    #[test]
    fn matches_the_published_gcm_vector() {
        // NIST GCM test case 14: zero key, zero IV, one zero block.
        let cipher = FieldCipher { key: [0; 32] };
        let iv = [0u8; IV_LEN];
        let tag = hex::decode("d0d1c8a799996bf0265b98b5d48ab919").unwrap();
        let ciphertext = hex::decode("cea7403d4d606b6e074ec5d3baf39d18").unwrap();
        let value = B64.encode([&iv[..], &tag, &ciphertext].concat());
        assert_eq!(cipher.decrypt(&value).unwrap(), "\0".repeat(16));
    }

    #[test]
    fn round_trips_and_rejects_tampering() {
        let cipher = FieldCipher::generate();
        let sealed = cipher.encrypt_b64("pässword 1").unwrap();
        assert_eq!(cipher.decrypt_b64(&sealed).unwrap(), "pässword 1");

        let mut raw = B64.decode(&sealed).unwrap();
        *raw.last_mut().unwrap() ^= 1;
        assert!(cipher.decrypt_b64(&B64.encode(raw)).is_err());
        assert!(cipher.decrypt_b64("").is_err());
        assert!(FieldCipher::generate().decrypt_b64(&sealed).is_err());
    }
}

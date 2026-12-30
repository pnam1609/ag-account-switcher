//! RFC 5869 HKDF-SHA256 + AES-256-GCM (with profile-bound AAD) Vault envelope cipher.

use aes_gcm::{
    aead::{Aead, KeyInit, Payload},
    Aes256Gcm, Nonce,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use hkdf::Hkdf;
use rand::{rngs::OsRng, RngCore};
use sha2::Sha256;

const ENVELOPE_HEADER: &str = "agsv3:";
const HKDF_SALT: &[u8] = b"ag-account-switcher.vault.salt.v3";
const HKDF_INFO: &[u8] = b"ag-account-switcher.vault.aead.v3";
const NONCE_BYTES: usize = 12;

fn derive_aead_key() -> Result<[u8; 32], String> {
    let hw_id = machine_uid::get().unwrap_or_else(|_| "ag-local-workstation-seed".to_string());
    let hk = Hkdf::<Sha256>::new(Some(HKDF_SALT), hw_id.as_bytes());
    let mut okm = [0u8; 32];
    hk.expand(HKDF_INFO, &mut okm)
        .map_err(|_| "HKDF key expansion failed".to_string())?;
    Ok(okm)
}

pub fn is_sealed(raw: &str) -> bool {
    raw.starts_with(ENVELOPE_HEADER)
}

/// Seal a secret string using AES-256-GCM bound to `associated_context` (`profile_id`).
pub fn seal_secret(plaintext: &str, associated_context: &str) -> Result<String, String> {
    if plaintext.is_empty() || is_sealed(plaintext) {
        return Ok(plaintext.to_string());
    }

    let key = derive_aead_key()?;
    let aead = Aes256Gcm::new(&key.into());

    let mut nonce_raw = [0u8; NONCE_BYTES];
    OsRng.fill_bytes(&mut nonce_raw);

    let ct = aead
        .encrypt(
            Nonce::from_slice(&nonce_raw),
            Payload {
                msg: plaintext.as_bytes(),
                aad: associated_context.as_bytes(),
            },
        )
        .map_err(|_| "Vault AEAD seal failed".to_string())?;

    let mut combined = Vec::with_capacity(NONCE_BYTES + ct.len());
    combined.extend_from_slice(&nonce_raw);
    combined.extend_from_slice(&ct);

    Ok(format!(
        "{}{}",
        ENVELOPE_HEADER,
        URL_SAFE_NO_PAD.encode(&combined)
    ))
}

/// Unseal an `agsv3:` token string verifying `associated_context` (`profile_id`) AAD integrity.
pub fn open_secret(sealed: &str, associated_context: &str) -> Result<String, String> {
    if sealed.is_empty() {
        return Ok(String::new());
    }
    let Some(encoded) = sealed.strip_prefix(ENVELOPE_HEADER) else {
        return Err("Unsupported or unsealed vault token format".to_string());
    };

    let combined = URL_SAFE_NO_PAD
        .decode(encoded.trim())
        .map_err(|e| format!("Invalid vault ciphertext encoding: {}", e))?;
    if combined.len() <= NONCE_BYTES {
        return Err("Truncated vault AEAD envelope".to_string());
    }

    let (nonce_slice, ct_slice) = combined.split_at(NONCE_BYTES);
    let key = derive_aead_key()?;
    let aead = Aes256Gcm::new(&key.into());

    let pt = aead
        .decrypt(
            Nonce::from_slice(nonce_slice),
            Payload {
                msg: ct_slice,
                aad: associated_context.as_bytes(),
            },
        )
        .map_err(|_| {
            "Vault AEAD authentication failed (corrupted or mismatched AAD)".to_string()
        })?;

    String::from_utf8(pt).map_err(|e| format!("Decrypted secret is invalid UTF-8: {}", e))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hkdf_aead_binds_profile_aad_and_uses_unique_nonces() {
        let token = "1//0g_clean_room_secret";
        let s1 = seal_secret(token, "profile-alpha").unwrap();
        let s2 = seal_secret(token, "profile-alpha").unwrap();

        assert!(is_sealed(&s1));
        assert_ne!(s1, s2);
        assert_eq!(open_secret(&s1, "profile-alpha").unwrap(), token);

        // Swapping ciphertext onto a different profile ID MUST fail AAD authentication!
        assert!(open_secret(&s1, "profile-beta").is_err());
    }
}

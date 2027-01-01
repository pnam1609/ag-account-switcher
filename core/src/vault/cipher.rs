//! RFC 5869 HKDF-SHA256 + AES-256-GCM (with profile-bound AAD) Vault envelope cipher.

use aes_gcm::{
    aead::{Aead, KeyInit, Payload},
    Aes256Gcm, Nonce,
};
use base64::{
    engine::general_purpose::{STANDARD, STANDARD_NO_PAD, URL_SAFE_NO_PAD},
    Engine as _,
};
use hkdf::Hkdf;
use rand::{rngs::OsRng, RngCore};
use sha2::{Digest, Sha256};

const ENVELOPE_HEADER: &str = "agsv3:";
const LEGACY_V1_HEADER: &str = "ags_enc_v2_";
const LEGACY_V1_KDF_PREFIX: &str = "antigravity-account-switcher:vault-v1:";
const HKDF_SALT: &[u8] = b"ag-account-switcher.vault.salt.v3";
const HKDF_INFO: &[u8] = b"ag-account-switcher.vault.aead.v3";
const NONCE_BYTES: usize = 12;

fn resolve_machine_uid() -> String {
    match machine_uid::get() {
        Ok(uid) if !uid.trim().is_empty() => uid,
        Ok(_) => {
            static WARN_EMPTY_UID: std::sync::Once = std::sync::Once::new();
            WARN_EMPTY_UID.call_once(|| {
                tracing::warn!(
                    "machine_uid::get() returned an empty identifier; falling back to local workstation vault seed"
                );
            });
            "ag-local-workstation-seed".to_string()
        }
        Err(err) => {
            static WARN_MISSING_UID: std::sync::Once = std::sync::Once::new();
            WARN_MISSING_UID.call_once(|| {
                tracing::warn!(
                    error = %err,
                    "machine_uid::get() failed; falling back to local workstation vault seed"
                );
            });
            "ag-local-workstation-seed".to_string()
        }
    }
}

fn derive_aead_key() -> Result<[u8; 32], String> {
    let hw_id = resolve_machine_uid();
    let hk = Hkdf::<Sha256>::new(Some(HKDF_SALT), hw_id.as_bytes());
    let mut okm = [0u8; 32];
    hk.expand(HKDF_INFO, &mut okm)
        .map_err(|_| "HKDF key expansion failed".to_string())?;
    Ok(okm)
}

fn derive_legacy_v1_key(hw_id: &str) -> [u8; 32] {
    let digest = Sha256::digest(format!("{}{}", LEGACY_V1_KDF_PREFIX, hw_id).as_bytes());
    let mut key = [0u8; 32];
    key.copy_from_slice(&digest);
    key
}

fn decode_legacy_b64(segment: &str, label: &str) -> Result<Vec<u8>, String> {
    let trimmed = segment.trim().trim_end_matches('=');
    STANDARD_NO_PAD
        .decode(trimmed)
        .or_else(|_| URL_SAFE_NO_PAD.decode(trimmed))
        .or_else(|_| STANDARD.decode(segment.trim()))
        .map_err(|e| format!("Invalid legacy vault {} encoding: {}", label, e))
}

fn open_legacy_v1_secret(legacy_body: &str) -> Result<String, String> {
    let Some((nonce_b64, ct_b64)) = legacy_body.trim().split_once('.') else {
        return Err("Malformed legacy vault ciphertext envelope".to_string());
    };
    let nonce_bytes = decode_legacy_b64(nonce_b64, "nonce")?;
    if nonce_bytes.len() != NONCE_BYTES {
        return Err("Invalid legacy vault nonce length".to_string());
    }
    let ct_bytes = decode_legacy_b64(ct_b64, "ciphertext")?;

    let primary_hw = resolve_machine_uid();
    for candidate_hw in [primary_hw.as_str(), "fallback-local-machine-id"] {
        let key = derive_legacy_v1_key(candidate_hw);
        let aead = Aes256Gcm::new(&key.into());
        if let Ok(pt) = aead.decrypt(
            Nonce::from_slice(&nonce_bytes),
            Payload {
                msg: &ct_bytes,
                aad: &[],
            },
        ) {
            return String::from_utf8(pt)
                .map_err(|e| format!("Decrypted legacy secret is invalid UTF-8: {}", e));
        }
    }

    Err("Legacy vault AEAD authentication failed".to_string())
}

pub fn is_sealed(raw: &str) -> bool {
    raw.starts_with(ENVELOPE_HEADER)
}

pub fn is_cipher_envelope(raw: &str) -> bool {
    let trimmed = raw.trim();
    trimmed.starts_with(ENVELOPE_HEADER) || trimmed.starts_with(LEGACY_V1_HEADER)
}

/// Seal a secret string using AES-256-GCM bound to `associated_context` (`profile_id`).
pub fn seal_secret(plaintext: &str, associated_context: &str) -> Result<String, String> {
    if plaintext.is_empty() {
        return Ok(String::new());
    }
    if is_sealed(plaintext) {
        open_secret(plaintext, associated_context).map_err(|e| {
            format!(
                "Cannot reuse sealed vault secret with mismatched or invalid associated context: {}",
                e
            )
        })?;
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

/// Unseal an `agsv3:` token string verifying `associated_context` (`profile_id`) AAD integrity,
/// with read-only fallback support for legacy `v1` (`ags_enc_v2_`) envelopes during auto-migration.
pub fn open_secret(sealed: &str, associated_context: &str) -> Result<String, String> {
    if sealed.is_empty() {
        return Ok(String::new());
    }
    if let Some(legacy_body) = sealed.strip_prefix(LEGACY_V1_HEADER) {
        return open_legacy_v1_secret(legacy_body);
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
pub(crate) fn seal_legacy_v1_for_test(plaintext: &str) -> String {
    let hw_id = machine_uid::get().unwrap_or_else(|_| "ag-local-workstation-seed".to_string());
    let key = derive_legacy_v1_key(&hw_id);
    let aead = Aes256Gcm::new(&key.into());
    let mut nonce_raw = [0u8; NONCE_BYTES];
    OsRng.fill_bytes(&mut nonce_raw);
    let ct = aead
        .encrypt(
            Nonce::from_slice(&nonce_raw),
            Payload {
                msg: plaintext.as_bytes(),
                aad: &[],
            },
        )
        .unwrap();
    format!(
        "{}{}.{}",
        LEGACY_V1_HEADER,
        STANDARD_NO_PAD.encode(nonce_raw),
        STANDARD_NO_PAD.encode(ct)
    )
}

#[cfg(test)]
pub(crate) fn seal_with_custom_hw_for_test(
    plaintext: &str,
    associated_context: &str,
    custom_hw_id: &str,
) -> String {
    let hk = Hkdf::<Sha256>::new(Some(HKDF_SALT), custom_hw_id.as_bytes());
    let mut okm = [0u8; 32];
    hk.expand(HKDF_INFO, &mut okm).unwrap();
    let aead = Aes256Gcm::new(&okm.into());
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
        .unwrap();
    let mut combined = Vec::with_capacity(NONCE_BYTES + ct.len());
    combined.extend_from_slice(&nonce_raw);
    combined.extend_from_slice(&ct);
    format!("{}{}", ENVELOPE_HEADER, URL_SAFE_NO_PAD.encode(&combined))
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

        // Read-only legacy `ags_enc_v2_` fallback decrypts cleanly for migration
        let legacy = seal_legacy_v1_for_test("1//0g_legacy_v1_token");
        assert!(!is_sealed(&legacy));
        assert_eq!(
            open_secret(&legacy, "profile-alpha").unwrap(),
            "1//0g_legacy_v1_token"
        );
    }

    #[test]
    fn seal_secret_verifies_associated_context_for_already_sealed_input() {
        let sealed = seal_secret("1//0g_aad_bound_secret", "profile-alpha").unwrap();

        // Re-sealing with matching AAD is idempotent
        assert_eq!(seal_secret(&sealed, "profile-alpha").unwrap(), sealed);

        // Re-sealing with mismatched AAD MUST fail closed
        let err = seal_secret(&sealed, "profile-beta").unwrap_err();
        assert!(err.contains("mismatched or invalid associated context"));

        // Malformed `agsv3:` envelope MUST also fail closed
        let corrupt_err = seal_secret("agsv3:!!!corrupt!!!", "profile-alpha").unwrap_err();
        assert!(corrupt_err.contains("mismatched or invalid associated context"));
    }
}

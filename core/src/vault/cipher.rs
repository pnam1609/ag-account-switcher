//! RFC 5869 HKDF-SHA256 + AES-256-GCM (profile-bound AAD) local vault cipher
//! and Argon2id + AES-256-GCM (KDF-header-bound AAD) portable encrypted backup cipher.

use aes_gcm::{
    aead::{Aead, KeyInit, Payload},
    Aes256Gcm, Nonce,
};
use argon2::{Algorithm, Argon2, Params, Version};
use base64::{
    engine::general_purpose::{STANDARD, STANDARD_NO_PAD, URL_SAFE_NO_PAD},
    Engine as _,
};
use hkdf::Hkdf;
use rand::{rngs::OsRng, RngCore};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

const ENVELOPE_HEADER: &str = "agsv3:";
const LEGACY_V1_HEADER: &str = "ags_enc_v2_";
const LEGACY_V1_KDF_PREFIX: &str = "antigravity-account-switcher:vault-v1:";
const HKDF_SALT: &[u8] = b"ag-account-switcher.vault.salt.v3";
const HKDF_INFO: &[u8] = b"ag-account-switcher.vault.aead.v3";
const NONCE_BYTES: usize = 12;
const GCM_TAG_BYTES: usize = 16;

pub(crate) const LEGACY_STATIC_WORKSTATION_SEED: &str = "ag-local-workstation-seed";
pub(crate) const MACHINE_SEED_FILENAME: &str = ".machine-seed";
pub(crate) const MACHINE_SEED_BYTES: usize = 32;

pub const ARCHIVE_MAGIC_V3_ENCRYPTED: &str = "ag-account-switcher-archive-v3-encrypted";
pub const PORTABLE_CIPHER_HEADER: &str = "agsv3p:";
pub const PORTABLE_KDF_NAME: &str = "argon2id";
pub const PORTABLE_ARGON2_M_COST_KIB: u32 = 65_536; // 64 MiB
pub const PORTABLE_ARGON2_T_COST: u32 = 3;
pub const PORTABLE_ARGON2_P_COST: u32 = 1;
pub const PORTABLE_SALT_BYTES: usize = 16;
pub const MIN_BACKUP_PASSPHRASE_CHARS: usize = 8;

const MIN_DECRYPT_M_COST_KIB: u32 = 19_456; // 19 MiB OWASP floor
const MAX_DECRYPT_M_COST_KIB: u32 = 262_144; // 256 MiB DoS cap
const MIN_DECRYPT_T_COST: u32 = 1;
const MAX_DECRYPT_T_COST: u32 = 10;
const MIN_DECRYPT_P_COST: u32 = 1;
const MAX_DECRYPT_P_COST: u32 = 4;
const MIN_PORTABLE_SALT_BYTES: usize = 16;
const MAX_PORTABLE_SALT_BYTES: usize = 64;

/// Zeroizing passphrase wrapper with redacted `Debug` formatting (`SEC-003`).
#[derive(Clone, PartialEq, Eq)]
pub struct BackupPassphrase(Zeroizing<String>);

impl BackupPassphrase {
    pub fn new(raw: String) -> Self {
        Self(Zeroizing::new(raw))
    }

    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl std::fmt::Debug for BackupPassphrase {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("BackupPassphrase([REDACTED])")
    }
}

/// Encrypted portable backup archive envelope (`ag-account-switcher-archive-v3-encrypted`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PortableEncryptedArchiveV3 {
    pub magic: String,
    pub kdf: String,
    pub m_cost: u32,
    pub t_cost: u32,
    pub p_cost: u32,
    pub salt: String,
    pub ciphertext: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PortableCipherError {
    WeakPassphrase(String),
    PassphraseRequired(String),
    AuthenticationFailed(String),
    InvalidFormat(String),
}

impl std::fmt::Display for PortableCipherError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::WeakPassphrase(m)
            | Self::PassphraseRequired(m)
            | Self::AuthenticationFailed(m)
            | Self::InvalidFormat(m) => f.write_str(m),
        }
    }
}

/// Resolve the OS hardware machine UID when available; returns `None` on containers/VMs
/// where `machine_uid::get()` fails or returns an empty/whitespace identifier.
pub(crate) fn resolve_live_machine_uid() -> Option<String> {
    match machine_uid::get() {
        Ok(uid) if !uid.trim().is_empty() => Some(uid),
        Ok(_) => {
            static WARN_EMPTY_UID: std::sync::Once = std::sync::Once::new();
            WARN_EMPTY_UID.call_once(|| {
                tracing::warn!(
                    "machine_uid::get() returned an empty identifier; using per-vault .machine-seed"
                );
            });
            None
        }
        Err(err) => {
            static WARN_MISSING_UID: std::sync::Once = std::sync::Once::new();
            WARN_MISSING_UID.call_once(|| {
                tracing::warn!(
                    error = %err,
                    "machine_uid::get() failed; using per-vault .machine-seed"
                );
            });
            None
        }
    }
}

/// Generate a fresh 32-byte (256-bit) cryptographically random hex seed for headless/container vaults.
pub(crate) fn generate_random_machine_seed_hex() -> Zeroizing<String> {
    let mut raw = Zeroizing::new([0u8; MACHINE_SEED_BYTES]);
    OsRng.fill_bytes(&mut *raw);
    let mut hex = String::with_capacity(MACHINE_SEED_BYTES * 2);
    for &b in raw.iter() {
        use std::fmt::Write as _;
        let _ = write!(&mut hex, "{:02x}", b);
    }
    Zeroizing::new(hex)
}

fn resolve_default_seed() -> String {
    resolve_live_machine_uid().unwrap_or_else(|| LEGACY_STATIC_WORKSTATION_SEED.to_string())
}

fn derive_aead_key_for_seed(seed: &str) -> Result<Zeroizing<[u8; 32]>, String> {
    let hk = Hkdf::<Sha256>::new(Some(HKDF_SALT), seed.as_bytes());
    let mut okm = Zeroizing::new([0u8; 32]);
    hk.expand(HKDF_INFO, &mut *okm)
        .map_err(|_| "HKDF key expansion failed".to_string())?;
    Ok(okm)
}

fn derive_legacy_v1_key(hw_id: &str) -> Zeroizing<[u8; 32]> {
    let digest = Sha256::digest(format!("{}{}", LEGACY_V1_KDF_PREFIX, hw_id).as_bytes());
    let mut key = Zeroizing::new([0u8; 32]);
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

fn open_legacy_v1_secret(
    legacy_body: &str,
    primary_seed: &str,
    allow_legacy_static_fallback: bool,
) -> Result<String, String> {
    let Some((nonce_b64, ct_b64)) = legacy_body.trim().split_once('.') else {
        return Err("Malformed legacy vault ciphertext envelope".to_string());
    };
    let nonce_bytes = decode_legacy_b64(nonce_b64, "nonce")?;
    if nonce_bytes.len() != NONCE_BYTES {
        return Err("Invalid legacy vault nonce length".to_string());
    }
    let ct_bytes = decode_legacy_b64(ct_b64, "ciphertext")?;

    let mut candidates: Vec<&str> = vec![primary_seed];
    if allow_legacy_static_fallback && primary_seed != LEGACY_STATIC_WORKSTATION_SEED {
        candidates.push(LEGACY_STATIC_WORKSTATION_SEED);
    }
    candidates.push("fallback-local-machine-id");

    for candidate_hw in candidates {
        let key = derive_legacy_v1_key(candidate_hw);
        let aead = Aes256Gcm::new((&*key).into());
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

/// Seal a secret string using AES-256-GCM bound to `associated_context` (`profile_id`)
/// with an explicit local vault seed (`machine_uid` or per-vault `.machine-seed`).
pub fn seal_secret_with_seed(
    plaintext: &str,
    associated_context: &str,
    primary_seed: &str,
) -> Result<String, String> {
    if plaintext.is_empty() {
        return Ok(String::new());
    }
    if is_sealed(plaintext) {
        open_secret_with_seed(plaintext, associated_context, primary_seed, false).map_err(|e| {
            format!(
                "Cannot reuse sealed vault secret with mismatched or invalid associated context: {}",
                e
            )
        })?;
        return Ok(plaintext.to_string());
    }

    let key = derive_aead_key_for_seed(primary_seed)?;
    let aead = Aes256Gcm::new((&*key).into());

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

/// Unseal an `agsv3:` (or legacy `ags_enc_v2_`) token string using `primary_seed`.
/// Returns `(plaintext, migrated_from_legacy)` where `migrated_from_legacy` is `true`
/// if decryption relied on legacy `ags_enc_v2_` or the legacy static container fallback seed.
pub fn open_secret_with_seed(
    sealed: &str,
    associated_context: &str,
    primary_seed: &str,
    allow_legacy_static_fallback: bool,
) -> Result<(String, bool), String> {
    if sealed.is_empty() {
        return Ok((String::new(), false));
    }
    if let Some(legacy_body) = sealed.strip_prefix(LEGACY_V1_HEADER) {
        let pt = open_legacy_v1_secret(legacy_body, primary_seed, allow_legacy_static_fallback)?;
        return Ok((pt, true));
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
    let key = derive_aead_key_for_seed(primary_seed)?;
    let aead = Aes256Gcm::new((&*key).into());

    if let Ok(pt) = aead.decrypt(
        Nonce::from_slice(nonce_slice),
        Payload {
            msg: ct_slice,
            aad: associated_context.as_bytes(),
        },
    ) {
        let text = String::from_utf8(pt)
            .map_err(|e| format!("Decrypted secret is invalid UTF-8: {}", e))?;
        return Ok((text, false));
    }

    if allow_legacy_static_fallback && primary_seed != LEGACY_STATIC_WORKSTATION_SEED {
        let legacy_key = derive_aead_key_for_seed(LEGACY_STATIC_WORKSTATION_SEED)?;
        let legacy_aead = Aes256Gcm::new((&*legacy_key).into());
        if let Ok(pt) = legacy_aead.decrypt(
            Nonce::from_slice(nonce_slice),
            Payload {
                msg: ct_slice,
                aad: associated_context.as_bytes(),
            },
        ) {
            let text = String::from_utf8(pt)
                .map_err(|e| format!("Decrypted secret is invalid UTF-8: {}", e))?;
            return Ok((text, true));
        }
    }

    Err("Vault AEAD authentication failed (corrupted or mismatched AAD)".to_string())
}

/// Seal a secret string using AES-256-GCM bound to `associated_context` (`profile_id`).
pub fn seal_secret(plaintext: &str, associated_context: &str) -> Result<String, String> {
    let seed = resolve_default_seed();
    seal_secret_with_seed(plaintext, associated_context, &seed)
}

/// Unseal an `agsv3:` token string verifying `associated_context` (`profile_id`) AAD integrity,
/// with read-only fallback support for legacy `v1` (`ags_enc_v2_`) envelopes during auto-migration.
pub fn open_secret(sealed: &str, associated_context: &str) -> Result<String, String> {
    let seed = resolve_default_seed();
    let allow_fallback = seed == LEGACY_STATIC_WORKSTATION_SEED;
    open_secret_with_seed(sealed, associated_context, &seed, allow_fallback).map(|(pt, _)| pt)
}

// ---------------------------------------------------------------------------
// Argon2id + AES-256-GCM (KDF-Header AAD) Portable Backup Cipher (`agsv3p:`)
// ---------------------------------------------------------------------------

/// Validate a portable backup passphrase. Preserves exact UTF-8 bytes (no trimming)
/// and requires at least 8 Unicode scalar values (`MIN_BACKUP_PASSPHRASE_CHARS`).
pub fn validate_backup_passphrase(passphrase: &str) -> Result<(), PortableCipherError> {
    if passphrase.is_empty() || passphrase.chars().count() < MIN_BACKUP_PASSPHRASE_CHARS {
        return Err(PortableCipherError::WeakPassphrase(format!(
            "Backup passphrase must be at least {} characters long.",
            MIN_BACKUP_PASSPHRASE_CHARS
        )));
    }
    Ok(())
}

fn build_portable_aad(
    magic: &str,
    kdf: &str,
    m_cost: u32,
    t_cost: u32,
    p_cost: u32,
    salt_b64: &str,
) -> String {
    format!(
        "{}|{}|m={}|t={}|p={}|salt={}",
        magic, kdf, m_cost, t_cost, p_cost, salt_b64
    )
}

fn derive_portable_argon2id_key(
    passphrase: &str,
    salt: &[u8],
    m_cost: u32,
    t_cost: u32,
    p_cost: u32,
) -> Result<Zeroizing<[u8; 32]>, PortableCipherError> {
    let params = Params::new(m_cost, t_cost, p_cost, Some(32)).map_err(|e| {
        PortableCipherError::InvalidFormat(format!("Invalid Argon2id KDF parameters: {}", e))
    })?;
    let argon2 = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
    let mut key = Zeroizing::new([0u8; 32]);
    argon2
        .hash_password_into(passphrase.as_bytes(), salt, &mut *key)
        .map_err(|e| {
            PortableCipherError::InvalidFormat(format!("Argon2id key derivation failed: {}", e))
        })?;
    Ok(key)
}

fn validate_portable_archive_structure(
    archive: &PortableEncryptedArchiveV3,
    min_m_cost_kib: u32,
) -> Result<(Vec<u8>, Vec<u8>), PortableCipherError> {
    if archive.magic != ARCHIVE_MAGIC_V3_ENCRYPTED {
        return Err(PortableCipherError::InvalidFormat(format!(
            "Unsupported encrypted backup magic '{}'",
            archive.magic
        )));
    }
    if archive.kdf != PORTABLE_KDF_NAME {
        return Err(PortableCipherError::InvalidFormat(format!(
            "Unsupported backup KDF '{}' (expected '{}')",
            archive.kdf, PORTABLE_KDF_NAME
        )));
    }
    if !(min_m_cost_kib..=MAX_DECRYPT_M_COST_KIB).contains(&archive.m_cost)
        || !(MIN_DECRYPT_T_COST..=MAX_DECRYPT_T_COST).contains(&archive.t_cost)
        || !(MIN_DECRYPT_P_COST..=MAX_DECRYPT_P_COST).contains(&archive.p_cost)
    {
        return Err(PortableCipherError::InvalidFormat(format!(
            "Backup Argon2id parameters out of safe bounds (m_cost={}, t_cost={}, p_cost={})",
            archive.m_cost, archive.t_cost, archive.p_cost
        )));
    }
    if archive.salt.bytes().any(|b| b.is_ascii_whitespace()) {
        return Err(PortableCipherError::InvalidFormat(
            "Invalid backup KDF salt encoding".to_string(),
        ));
    }
    let salt_bytes = URL_SAFE_NO_PAD
        .decode(archive.salt.as_bytes())
        .map_err(|e| {
            PortableCipherError::InvalidFormat(format!("Invalid backup KDF salt encoding: {}", e))
        })?;
    if !(MIN_PORTABLE_SALT_BYTES..=MAX_PORTABLE_SALT_BYTES).contains(&salt_bytes.len()) {
        return Err(PortableCipherError::InvalidFormat(format!(
            "Invalid backup KDF salt length ({} bytes)",
            salt_bytes.len()
        )));
    }
    let Some(encoded_ct) = archive.ciphertext.strip_prefix(PORTABLE_CIPHER_HEADER) else {
        return Err(PortableCipherError::InvalidFormat(
            "Unsupported encrypted backup ciphertext prefix (expected 'agsv3p:')".to_string(),
        ));
    };
    if encoded_ct.bytes().any(|b| b.is_ascii_whitespace()) {
        return Err(PortableCipherError::InvalidFormat(
            "Invalid encrypted backup ciphertext encoding".to_string(),
        ));
    }
    let combined = URL_SAFE_NO_PAD.decode(encoded_ct.as_bytes()).map_err(|e| {
        PortableCipherError::InvalidFormat(format!(
            "Invalid encrypted backup ciphertext encoding: {}",
            e
        ))
    })?;
    if combined.len() < NONCE_BYTES + GCM_TAG_BYTES {
        return Err(PortableCipherError::InvalidFormat(
            "Truncated encrypted backup ciphertext envelope".to_string(),
        ));
    }
    Ok((salt_bytes, combined))
}

fn seal_portable_payload_with_params(
    plaintext: &[u8],
    passphrase: &BackupPassphrase,
    m_cost: u32,
    t_cost: u32,
    p_cost: u32,
) -> Result<PortableEncryptedArchiveV3, PortableCipherError> {
    validate_backup_passphrase(passphrase.as_str())?;

    let mut salt_raw = [0u8; PORTABLE_SALT_BYTES];
    OsRng.fill_bytes(&mut salt_raw);
    let salt_b64 = URL_SAFE_NO_PAD.encode(salt_raw);

    let key = derive_portable_argon2id_key(passphrase.as_str(), &salt_raw, m_cost, t_cost, p_cost)?;
    let aead = Aes256Gcm::new((&*key).into());

    let mut nonce_raw = [0u8; NONCE_BYTES];
    OsRng.fill_bytes(&mut nonce_raw);

    let aad = build_portable_aad(
        ARCHIVE_MAGIC_V3_ENCRYPTED,
        PORTABLE_KDF_NAME,
        m_cost,
        t_cost,
        p_cost,
        &salt_b64,
    );

    let ct = aead
        .encrypt(
            Nonce::from_slice(&nonce_raw),
            Payload {
                msg: plaintext,
                aad: aad.as_bytes(),
            },
        )
        .map_err(|_| {
            PortableCipherError::InvalidFormat("Portable backup AEAD encryption failed".to_string())
        })?;

    let mut combined = Vec::with_capacity(NONCE_BYTES + ct.len());
    combined.extend_from_slice(&nonce_raw);
    combined.extend_from_slice(&ct);

    Ok(PortableEncryptedArchiveV3 {
        magic: ARCHIVE_MAGIC_V3_ENCRYPTED.to_string(),
        kdf: PORTABLE_KDF_NAME.to_string(),
        m_cost,
        t_cost,
        p_cost,
        salt: salt_b64,
        ciphertext: format!(
            "{}{}",
            PORTABLE_CIPHER_HEADER,
            URL_SAFE_NO_PAD.encode(&combined)
        ),
    })
}

fn open_portable_payload_with_min_m_cost(
    archive: &PortableEncryptedArchiveV3,
    passphrase: Option<&BackupPassphrase>,
    min_m_cost_kib: u32,
) -> Result<Zeroizing<Vec<u8>>, PortableCipherError> {
    let (salt_bytes, combined) = validate_portable_archive_structure(archive, min_m_cost_kib)?;

    let Some(pass) = passphrase.filter(|p| !p.is_empty()) else {
        return Err(PortableCipherError::PassphraseRequired(
            "This backup archive is encrypted. Provide the backup passphrase to decrypt and import it."
                .to_string(),
        ));
    };

    let key = derive_portable_argon2id_key(
        pass.as_str(),
        &salt_bytes,
        archive.m_cost,
        archive.t_cost,
        archive.p_cost,
    )?;
    let aead = Aes256Gcm::new((&*key).into());

    let (nonce_slice, ct_slice) = combined.split_at(NONCE_BYTES);
    let aad = build_portable_aad(
        &archive.magic,
        &archive.kdf,
        archive.m_cost,
        archive.t_cost,
        archive.p_cost,
        &archive.salt,
    );

    let pt = aead
        .decrypt(
            Nonce::from_slice(nonce_slice),
            Payload {
                msg: ct_slice,
                aad: aad.as_bytes(),
            },
        )
        .map_err(|_| {
            PortableCipherError::AuthenticationFailed(
                "Unable to decrypt backup archive (wrong passphrase or corrupted/tampered archive)."
                    .to_string(),
            )
        })?;

    Ok(Zeroizing::new(pt))
}

/// Encrypt a portable backup JSON payload with OWASP Argon2id (`64 MiB`, `t=3`, `p=1`)
/// and AES-256-GCM with canonical KDF header AAD (`agsv3p:`).
pub fn seal_portable_payload(
    plaintext: &[u8],
    passphrase: &BackupPassphrase,
) -> Result<PortableEncryptedArchiveV3, PortableCipherError> {
    seal_portable_payload_with_params(
        plaintext,
        passphrase,
        PORTABLE_ARGON2_M_COST_KIB,
        PORTABLE_ARGON2_T_COST,
        PORTABLE_ARGON2_P_COST,
    )
}

/// Validate and decrypt a `PortableEncryptedArchiveV3` envelope using Argon2id + AES-256-GCM AAD.
pub fn open_portable_payload(
    archive: &PortableEncryptedArchiveV3,
    passphrase: Option<&BackupPassphrase>,
) -> Result<Zeroizing<Vec<u8>>, PortableCipherError> {
    open_portable_payload_with_min_m_cost(archive, passphrase, MIN_DECRYPT_M_COST_KIB)
}

#[doc(hidden)]
pub fn seal_portable_payload_fast_for_test(
    plaintext: &[u8],
    passphrase: &BackupPassphrase,
) -> Result<PortableEncryptedArchiveV3, PortableCipherError> {
    seal_portable_payload_with_params(plaintext, passphrase, 256, 1, 1)
}

#[doc(hidden)]
pub fn open_portable_payload_fast_for_test(
    archive: &PortableEncryptedArchiveV3,
    passphrase: Option<&BackupPassphrase>,
) -> Result<Zeroizing<Vec<u8>>, PortableCipherError> {
    open_portable_payload_with_min_m_cost(archive, passphrase, 64)
}

#[cfg(test)]
pub(crate) fn seal_legacy_v1_for_test(plaintext: &str) -> String {
    let hw_id = resolve_default_seed();
    let key = derive_legacy_v1_key(&hw_id);
    let aead = Aes256Gcm::new((&*key).into());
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
    seal_secret_with_seed(plaintext, associated_context, custom_hw_id).unwrap()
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

    #[test]
    fn backup_passphrase_debug_redacts_secret_and_preserves_exact_utf8_spaces() {
        let pass = BackupPassphrase::new("  spaced secret pass  ".to_string());
        let dbg = format!("{:?}", pass);
        assert!(!dbg.contains("spaced secret pass"));
        assert!(dbg.contains("[REDACTED]"));
        assert_eq!(pass.as_str(), "  spaced secret pass  ");

        // Boundary check: 7 chars rejected, 8 chars (including intentional spaces) accepted
        assert!(matches!(
            validate_backup_passphrase(""),
            Err(PortableCipherError::WeakPassphrase(_))
        ));
        assert!(matches!(
            validate_backup_passphrase("1234567"),
            Err(PortableCipherError::WeakPassphrase(_))
        ));
        assert!(validate_backup_passphrase("12345678").is_ok());
        assert!(validate_backup_passphrase("   ab   ").is_ok());
        // 8 multi-byte Unicode chars (e.g. Vietnamese / CJK) accepted
        assert!(validate_backup_passphrase("mậtkhẩu1").is_ok());
        assert!(matches!(
            validate_backup_passphrase("mậtkhẩu"),
            Err(PortableCipherError::WeakPassphrase(_))
        ));
    }

    #[test]
    fn portable_argon2id_archive_roundtrip_aad_tamper_and_dos_bounds() {
        let plaintext =
            br#"{"exported_at":1900000000,"profiles":[{"refresh_token":"1//0g_secret_token"}]}"#;
        let pass = BackupPassphrase::new("Correct Horse Battery 99!".to_string());
        let wrong_pass = BackupPassphrase::new("Wrong Horse Battery 99!".to_string());

        let enc1 = seal_portable_payload(plaintext, &pass).unwrap();
        let enc2 = seal_portable_payload(plaintext, &pass).unwrap();

        assert_eq!(enc1.magic, ARCHIVE_MAGIC_V3_ENCRYPTED);
        assert_eq!(enc1.kdf, "argon2id");
        assert_eq!(enc1.m_cost, 65_536);
        assert_eq!(enc1.t_cost, 3);
        assert_eq!(enc1.p_cost, 1);
        assert!(enc1.ciphertext.starts_with(PORTABLE_CIPHER_HEADER));
        assert_ne!(enc1.salt, enc2.salt, "Fresh 16-byte OsRng salt per export");
        assert_ne!(
            enc1.ciphertext, enc2.ciphertext,
            "Fresh 12-byte OsRng nonce per export"
        );
        assert!(!enc1.ciphertext.contains("1//0g_secret_token"));

        // 1. Correct passphrase decrypts exact bytes
        let dec = open_portable_payload(&enc1, Some(&pass)).unwrap();
        assert_eq!(&*dec, plaintext);

        // 2. Missing or empty passphrase -> PassphraseRequired
        assert!(matches!(
            open_portable_payload(&enc1, None),
            Err(PortableCipherError::PassphraseRequired(_))
        ));
        let empty = BackupPassphrase::new(String::new());
        assert!(matches!(
            open_portable_payload(&enc1, Some(&empty)),
            Err(PortableCipherError::PassphraseRequired(_))
        ));

        // 3. Wrong passphrase -> AuthenticationFailed
        assert!(matches!(
            open_portable_payload(&enc1, Some(&wrong_pass)),
            Err(PortableCipherError::AuthenticationFailed(_))
        ));

        // 4. Tampered KDF header fields (m_cost / t_cost / p_cost / salt) fail AEAD authentication!
        let mut bad_m = enc1.clone();
        bad_m.m_cost = 65_535;
        assert!(matches!(
            open_portable_payload(&bad_m, Some(&pass)),
            Err(PortableCipherError::AuthenticationFailed(_))
        ));

        let mut bad_t = enc1.clone();
        bad_t.t_cost = 2;
        assert!(matches!(
            open_portable_payload(&bad_t, Some(&pass)),
            Err(PortableCipherError::AuthenticationFailed(_))
        ));

        let mut bad_p = enc1.clone();
        bad_p.p_cost = 2;
        assert!(matches!(
            open_portable_payload(&bad_p, Some(&pass)),
            Err(PortableCipherError::AuthenticationFailed(_))
        ));

        let mut bad_salt = enc1.clone();
        bad_salt.salt = enc2.salt.clone();
        assert!(matches!(
            open_portable_payload(&bad_salt, Some(&pass)),
            Err(PortableCipherError::AuthenticationFailed(_))
        ));

        // 5. Direct AAD integrity proof: same Argon2id key & nonce, different AAD string -> fails AEAD!
        let salt_bytes = URL_SAFE_NO_PAD.decode(&enc1.salt).unwrap();
        let derived_key = derive_portable_argon2id_key(
            pass.as_str(),
            &salt_bytes,
            enc1.m_cost,
            enc1.t_cost,
            enc1.p_cost,
        )
        .unwrap();
        let combined = URL_SAFE_NO_PAD
            .decode(
                enc1.ciphertext
                    .strip_prefix(PORTABLE_CIPHER_HEADER)
                    .unwrap(),
            )
            .unwrap();
        let (nonce_slice, ct_slice) = combined.split_at(NONCE_BYTES);
        let tampered_aad = build_portable_aad(
            ARCHIVE_MAGIC_V3_ENCRYPTED,
            PORTABLE_KDF_NAME,
            enc1.m_cost,
            enc1.t_cost,
            enc1.p_cost,
            "tampered-salt-aad",
        );
        let aead = Aes256Gcm::new((&*derived_key).into());
        assert!(
            aead.decrypt(
                Nonce::from_slice(nonce_slice),
                Payload {
                    msg: ct_slice,
                    aad: tampered_aad.as_bytes(),
                },
            )
            .is_err(),
            "AAD mismatch must fail GCM auth even with exact same derived key and nonce"
        );

        // 6. DoS parameter bounds reject extreme m_cost / t_cost / p_cost BEFORE KDF allocation
        let mut dos_m = enc1.clone();
        dos_m.m_cost = 4_194_304; // 4 GiB
        assert!(matches!(
            open_portable_payload(&dos_m, Some(&pass)),
            Err(PortableCipherError::InvalidFormat(_))
        ));
        let mut low_m = enc1.clone();
        low_m.m_cost = 1024; // Below OWASP 19 MiB floor
        assert!(matches!(
            open_portable_payload(&low_m, Some(&pass)),
            Err(PortableCipherError::InvalidFormat(_))
        ));
        let mut dos_t = enc1.clone();
        dos_t.t_cost = 500;
        assert!(matches!(
            open_portable_payload(&dos_t, Some(&pass)),
            Err(PortableCipherError::InvalidFormat(_))
        ));
    }

    #[test]
    fn container_fallback_seed_migrates_legacy_static_ciphertext_read_only() {
        let legacy_ct = seal_secret_with_seed(
            "1//0g_legacy_container_token",
            "prof-1",
            LEGACY_STATIC_WORKSTATION_SEED,
        )
        .unwrap();
        let per_vault_seed = generate_random_machine_seed_hex();
        assert_eq!(per_vault_seed.len(), 64);

        // Without fallback enabled (normal machine), decryption fails closed
        assert!(open_secret_with_seed(&legacy_ct, "prof-1", &per_vault_seed, false).is_err());

        // With fallback enabled (headless container with .machine-seed), decrypts & flags migration=true
        let (pt, migrated) =
            open_secret_with_seed(&legacy_ct, "prof-1", &per_vault_seed, true).unwrap();
        assert_eq!(pt, "1//0g_legacy_container_token");
        assert!(migrated);

        // Fresh seal with per_vault_seed cannot be decrypted by static seed or another vault's seed
        let re_sealed = seal_secret_with_seed(&pt, "prof-1", &per_vault_seed).unwrap();
        let other_seed = generate_random_machine_seed_hex();
        assert_ne!(&*per_vault_seed, &*other_seed);
        assert!(open_secret_with_seed(&re_sealed, "prof-1", &other_seed, true).is_err());
        assert!(
            open_secret_with_seed(&re_sealed, "prof-1", LEGACY_STATIC_WORKSTATION_SEED, false)
                .is_err()
        );
    }

    #[test]
    fn portable_argon2id_empty_plaintext_roundtrips_symmetrically_and_rejects_27_byte_truncation() {
        let pass = BackupPassphrase::new("EmptyPlaintextPass!2027".to_string());

        // Exact 28-byte boundary (12B nonce + 16B GCM tag, 0B plaintext) roundtrips symmetrically
        let sealed_empty = seal_portable_payload(b"", &pass).unwrap();
        let raw_combined = URL_SAFE_NO_PAD
            .decode(
                sealed_empty
                    .ciphertext
                    .strip_prefix(PORTABLE_CIPHER_HEADER)
                    .unwrap(),
            )
            .unwrap();
        assert_eq!(raw_combined.len(), NONCE_BYTES + GCM_TAG_BYTES);

        let opened_empty = open_portable_payload(&sealed_empty, Some(&pass)).unwrap();
        assert!(opened_empty.is_empty());

        // 27-byte envelope (`min - 1`) is still rejected as truncated InvalidFormat
        let mut truncated = sealed_empty.clone();
        truncated.ciphertext = format!(
            "{}{}",
            PORTABLE_CIPHER_HEADER,
            URL_SAFE_NO_PAD.encode(&raw_combined[..NONCE_BYTES + GCM_TAG_BYTES - 1])
        );
        assert!(matches!(
            open_portable_payload(&truncated, Some(&pass)),
            Err(PortableCipherError::InvalidFormat(_))
        ));
    }
}

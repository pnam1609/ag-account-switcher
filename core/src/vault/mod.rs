pub mod cipher;

use crate::domain::{
    token_digest_hex, AccountProfile, GrantTrack, OAuthGrant, TelemetryIds, VaultManifest,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::fs::{self, OpenOptions};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};
use uuid::Uuid;

const DEFAULT_DIR_NAME: &str = ".antigravity-switcher";
const MANIFEST_FILENAME: &str = "index.json";
const PROFILES_DIRNAME: &str = "accounts";
const ADVISORY_LOCK_FILENAME: &str = ".vault.lock";
const MANIFEST_SCHEMA_V2: u32 = 2;
const TOMBSTONE_CAP: usize = 200;
const LOCK_WAIT_BUDGET: Duration = Duration::from_secs(3);
const STALE_LOCK_AGE: Duration = Duration::from_secs(15);

const ARCHIVE_MAGIC: &str = "ag-account-switcher-archive-v2";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ArchiveSummary {
    pub imported: usize,
    pub merged: usize,
    pub skipped: usize,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ArchiveExportReport {
    pub path: String,
    pub count: usize,
}

#[derive(Debug, Serialize, Deserialize)]
struct PortableArchive {
    magic: String,
    exported_at: i64,
    profiles: Vec<AccountProfile>,
}

struct AdvisoryLock {
    lock_file: PathBuf,
}

impl Drop for AdvisoryLock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.lock_file);
    }
}

/// Encrypted local account vault backed by `~/.antigravity-switcher/` (or `AG_SWITCHER_VAULT_DIR`).
pub struct Vault {
    base_dir: PathBuf,
}

impl Vault {
    pub fn open_default() -> Result<Self, String> {
        let dir = match std::env::var("AG_SWITCHER_VAULT_DIR") {
            Ok(val) if !val.trim().is_empty() => PathBuf::from(val.trim()),
            _ => dirs::home_dir()
                .ok_or_else(|| "Unable to determine user home directory".to_string())?
                .join(DEFAULT_DIR_NAME),
        };
        Self::open_at(dir)
    }

    pub fn open_at(base_dir: PathBuf) -> Result<Self, String> {
        fs::create_dir_all(base_dir.join(PROFILES_DIRNAME))
            .map_err(|e| format!("Failed creating vault directory {:?}: {}", base_dir, e))?;
        Ok(Self { base_dir })
    }

    pub fn root(&self) -> &Path {
        &self.base_dir
    }

    fn manifest_path(&self) -> PathBuf {
        self.base_dir.join(MANIFEST_FILENAME)
    }

    fn profile_file_path(&self, id: &str) -> Result<PathBuf, String> {
        ensure_safe_identifier(id, "account_id")?;
        Ok(self
            .base_dir
            .join(PROFILES_DIRNAME)
            .join(format!("{}.json", id)))
    }

    fn acquire_advisory_lock(&self) -> Result<AdvisoryLock, String> {
        let lock_file = self.base_dir.join(ADVISORY_LOCK_FILENAME);
        let deadline = Instant::now() + LOCK_WAIT_BUDGET;

        loop {
            match OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&lock_file)
            {
                Ok(_) => return Ok(AdvisoryLock { lock_file }),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                    let is_stale = fs::metadata(&lock_file)
                        .ok()
                        .and_then(|m| m.modified().ok())
                        .and_then(|t| SystemTime::now().duration_since(t).ok())
                        .is_some_and(|age| age >= STALE_LOCK_AGE);
                    if is_stale {
                        let _ = fs::remove_file(&lock_file);
                        continue;
                    }
                    if Instant::now() >= deadline {
                        let _ = fs::remove_file(&lock_file);
                        return OpenOptions::new()
                            .write(true)
                            .create_new(true)
                            .open(&lock_file)
                            .map(|_| AdvisoryLock {
                                lock_file: lock_file.clone(),
                            })
                            .map_err(|err| {
                                format!("Timed out waiting for vault lock {:?}: {}", lock_file, err)
                            });
                    }
                    std::thread::sleep(Duration::from_millis(15));
                }
                Err(e) => {
                    return Err(format!("Unable to open vault lock {:?}: {}", lock_file, e));
                }
            }
        }
    }

    pub fn load_manifest(&self) -> Result<VaultManifest, String> {
        let path = self.manifest_path();
        if !path.exists() {
            return Ok(VaultManifest {
                schema_version: MANIFEST_SCHEMA_V2,
                profile_ids: Vec::new(),
                last_active_id: None,
                tombstone_digests: Vec::new(),
            });
        }
        let raw = fs::read_to_string(&path)
            .map_err(|e| format!("Failed reading vault manifest {:?}: {}", path, e))?;
        let Ok(parsed) = serde_json::from_str::<VaultManifest>(&raw) else {
            return Ok(VaultManifest {
                schema_version: MANIFEST_SCHEMA_V2,
                profile_ids: Vec::new(),
                last_active_id: None,
                tombstone_digests: Vec::new(),
            });
        };
        Ok(parsed)
    }

    fn persist_manifest(&self, manifest: &VaultManifest) -> Result<(), String> {
        let bytes = serde_json::to_vec_pretty(manifest)
            .map_err(|e| format!("Failed encoding vault manifest: {}", e))?;
        write_atomic_private(&self.manifest_path(), &bytes)
    }

    pub fn suppressed_fingerprints(&self) -> HashSet<String> {
        self.load_manifest()
            .map(|m| m.tombstone_digests.into_iter().collect())
            .unwrap_or_default()
    }

    pub fn account_count(&self) -> usize {
        self.list_accounts().map(|v| v.len()).unwrap_or(0)
    }

    pub fn account_exists(&self, profile_id: &str) -> bool {
        let Ok(path) = self.profile_file_path(profile_id) else {
            return false;
        };
        path.is_file()
            && self
                .load_manifest()
                .map(|m| m.profile_ids.iter().any(|id| id == profile_id))
                .unwrap_or(false)
    }

    pub fn load_account(&self, profile_id: &str) -> Result<AccountProfile, String> {
        let path = self.profile_file_path(profile_id)?;
        let raw = fs::read_to_string(&path)
            .map_err(|e| format!("Unable to read account '{}': {}", profile_id, e))?;
        let mut profile: AccountProfile = serde_json::from_str(&raw)
            .map_err(|e| format!("Invalid account record '{}': {}", profile_id, e))?;
        unseal_profile_grants(&mut profile)?;
        Ok(profile)
    }

    pub fn list_accounts(&self) -> Result<Vec<AccountProfile>, String> {
        let manifest = self.load_manifest()?;
        let mut out = Vec::with_capacity(manifest.profile_ids.len());
        for id in &manifest.profile_ids {
            match self.load_account(id) {
                Ok(p) => out.push(p),
                Err(err) => {
                    tracing::warn!(profile_id = %id, error = %err, "Skipping incompatible or corrupted vault entry");
                }
            }
        }
        Ok(out)
    }

    pub fn save_account(&self, profile: &AccountProfile) -> Result<(), String> {
        let _guard = self.acquire_advisory_lock()?;
        self.save_account_under_lock(profile)
    }

    fn save_account_under_lock(&self, profile: &AccountProfile) -> Result<(), String> {
        let path = self.profile_file_path(&profile.id)?;
        let digests = profile.all_token_digests();

        let mut sealed_copy = profile.clone();
        seal_profile_grants(&mut sealed_copy)?;
        let bytes = serde_json::to_vec_pretty(&sealed_copy)
            .map_err(|e| format!("Failed serializing account '{}': {}", profile.id, e))?;
        write_atomic_private(&path, &bytes)?;

        let mut manifest = self.load_manifest()?;
        let mut changed = false;
        if !manifest.profile_ids.iter().any(|x| x == &profile.id) {
            manifest.profile_ids.push(profile.id.clone());
            changed = true;
        }
        let before_len = manifest.tombstone_digests.len();
        manifest
            .tombstone_digests
            .retain(|fp| !digests.iter().any(|d| d == fp));
        if manifest.tombstone_digests.len() != before_len {
            changed = true;
        }
        if manifest.schema_version != MANIFEST_SCHEMA_V2 {
            manifest.schema_version = MANIFEST_SCHEMA_V2;
            changed = true;
        }
        if changed {
            self.persist_manifest(&manifest)?;
        }
        Ok(())
    }

    pub fn save_account_if_exists(&self, profile: &AccountProfile) -> Result<bool, String> {
        let _guard = self.acquire_advisory_lock()?;
        let manifest = self.load_manifest()?;
        if !manifest.profile_ids.iter().any(|id| id == &profile.id)
            || !self.profile_file_path(&profile.id)?.is_file()
        {
            return Ok(false);
        }
        self.save_account_under_lock(profile)?;
        Ok(true)
    }

    pub fn set_last_active_account(&self, profile_id: &str) -> Result<(), String> {
        let _guard = self.acquire_advisory_lock()?;
        let mut manifest = self.load_manifest()?;
        if manifest.profile_ids.iter().any(|id| id == profile_id) {
            manifest.last_active_id = Some(profile_id.to_string());
            self.persist_manifest(&manifest)?;
        }
        Ok(())
    }

    pub fn remove_account(&self, profile_id: &str) -> Result<bool, String> {
        let _guard = self.acquire_advisory_lock()?;
        let path = self.profile_file_path(profile_id)?;
        let mut manifest = self.load_manifest()?;

        let removed_digests = self
            .load_account(profile_id)
            .map(|p| p.all_token_digests())
            .unwrap_or_default();

        let prev_count = manifest.profile_ids.len();
        manifest.profile_ids.retain(|id| id != profile_id);
        let file_existed = path.exists();
        if file_existed {
            fs::remove_file(&path)
                .map_err(|e| format!("Failed deleting account file {:?}: {}", path, e))?;
        }

        if manifest.profile_ids.len() == prev_count && !file_existed {
            return Ok(false);
        }

        if manifest.last_active_id.as_deref() == Some(profile_id) {
            manifest.last_active_id = None;
        }
        for fp in removed_digests {
            if !fp.is_empty() && !manifest.tombstone_digests.contains(&fp) {
                manifest.tombstone_digests.push(fp);
            }
        }
        if manifest.tombstone_digests.len() > TOMBSTONE_CAP {
            let drop_n = manifest.tombstone_digests.len() - TOMBSTONE_CAP;
            manifest.tombstone_digests.drain(0..drop_n);
        }
        self.persist_manifest(&manifest)?;
        Ok(true)
    }

    /// Upsert or merge an OAuth grant under `.vault.lock`.
    #[allow(clippy::too_many_arguments)]
    pub fn upsert_grant(
        &self,
        email_opt: Option<&str>,
        display_name: Option<String>,
        project_id: Option<String>,
        track: GrantTrack,
        grant: OAuthGrant,
        explicit_account_id: Option<&str>,
        honor_tombstones: bool,
    ) -> Result<Option<(AccountProfile, bool)>, String> {
        let _guard = self.acquire_advisory_lock()?;

        if honor_tombstones {
            let manifest = self.load_manifest()?;
            let digest = token_digest_hex(&grant.refresh_token);
            if !digest.is_empty() && manifest.tombstone_digests.contains(&digest) {
                return Ok(None);
            }
        }

        let existing_list = self.list_accounts()?;
        let matched_idx = if let Some(target_id) = explicit_account_id {
            let idx = existing_list
                .iter()
                .position(|p| p.id == target_id)
                .ok_or_else(|| format!("Target account '{}' does not exist in vault", target_id))?;
            if let Some(em) = email_opt.map(str::trim).filter(|s| !s.is_empty()) {
                if !existing_list[idx].email.eq_ignore_ascii_case(em) {
                    return Err(format!(
                        "OAuth account mismatch: authorized '{}' does not match '{}'",
                        em, existing_list[idx].email
                    ));
                }
            }
            Some(idx)
        } else if let Some(em) = email_opt.map(str::trim).filter(|s| !s.is_empty()) {
            existing_list
                .iter()
                .position(|p| p.email.eq_ignore_ascii_case(em))
        } else {
            None
        };

        let now = chrono::Utc::now().timestamp();
        if let Some(idx) = matched_idx {
            let mut updated = existing_list[idx].clone();
            if let Some(name) = display_name.filter(|s| !s.trim().is_empty()) {
                updated.display_name = Some(name);
            }
            if let Some(pid) = project_id.filter(|s| !s.trim().is_empty()) {
                updated.project_id = Some(pid);
            }
            if updated.telemetry.is_none() {
                updated.telemetry = Some(TelemetryIds::generate_random());
            }
            updated.preferred_track = track;
            updated.grants.insert(track, grant);
            updated.validation_blocked = false;
            updated.banned = false;
            updated.last_used = now;

            self.save_account_under_lock(&updated)?;
            Ok(Some((updated, false)))
        } else {
            let email = email_opt
                .map(str::trim)
                .filter(|s| s.contains('@'))
                .ok_or_else(|| {
                    "Valid email address is required when creating a new account".to_string()
                })?
                .to_string();
            let mut grants = BTreeMap::new();
            grants.insert(track, grant);
            let created = AccountProfile {
                id: Uuid::new_v4().to_string(),
                email,
                display_name: display_name.filter(|s| !s.trim().is_empty()),
                project_id: project_id.filter(|s| !s.trim().is_empty()),
                preferred_track: track,
                grants,
                telemetry: Some(TelemetryIds::generate_random()),
                quota: None,
                disabled: false,
                banned: false,
                validation_blocked: false,
                created_at: now,
                last_used: now,
            };
            self.save_account_under_lock(&created)?;
            Ok(Some((created, true)))
        }
    }

    pub fn write_aux_file_locked(&self, name: &str, bytes: &[u8]) -> Result<PathBuf, String> {
        ensure_safe_aux_filename(name)?;
        let _guard = self.acquire_advisory_lock()?;
        let target = self.base_dir.join(name);
        write_atomic_private(&target, bytes)?;
        Ok(target)
    }

    pub fn read_aux_file_locked(&self, name: &str) -> Result<Option<Vec<u8>>, String> {
        ensure_safe_aux_filename(name)?;
        let _guard = self.acquire_advisory_lock()?;
        let target = self.base_dir.join(name);
        if !target.exists() {
            return Ok(None);
        }
        fs::read(&target)
            .map(Some)
            .map_err(|e| format!("Failed reading aux file {:?}: {}", target, e))
    }

    pub fn remove_aux_file_locked(&self, name: &str) {
        if ensure_safe_aux_filename(name).is_ok() {
            if let Ok(_guard) = self.acquire_advisory_lock() {
                let _ = fs::remove_file(self.base_dir.join(name));
            }
        }
    }

    pub fn export_archive(&self, destination: &Path) -> Result<ArchiveExportReport, String> {
        let profiles = self.list_accounts()?;
        let archive = PortableArchive {
            magic: ARCHIVE_MAGIC.to_string(),
            exported_at: chrono::Utc::now().timestamp(),
            profiles: profiles.clone(),
        };
        if let Some(parent) = destination.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)
                    .map_err(|e| format!("Failed creating backup folder {:?}: {}", parent, e))?;
            }
        }
        let bytes = serde_json::to_vec_pretty(&archive)
            .map_err(|e| format!("Failed encoding backup archive: {}", e))?;
        write_atomic_private(destination, &bytes)?;
        Ok(ArchiveExportReport {
            path: destination.to_string_lossy().to_string(),
            count: profiles.len(),
        })
    }

    pub fn import_archive(&self, source: &Path) -> Result<ArchiveSummary, String> {
        let raw = fs::read_to_string(source)
            .map_err(|e| format!("Failed reading backup {:?}: {}", source, e))?;
        let parsed: PortableArchive = serde_json::from_str(&raw)
            .map_err(|e| format!("Invalid backup archive {:?}: {}", source, e))?;
        if parsed.magic != ARCHIVE_MAGIC {
            return Err(format!(
                "Unsupported backup format '{}' (expected '{}')",
                parsed.magic, ARCHIVE_MAGIC
            ));
        }

        let mut summary = ArchiveSummary {
            imported: 0,
            merged: 0,
            skipped: 0,
            warnings: Vec::new(),
        };

        for mut incoming in parsed.profiles {
            if !incoming.email.contains('@') || incoming.grants.is_empty() {
                summary.skipped += 1;
                continue;
            }
            let _ = unseal_profile_grants(&mut incoming);

            let _guard = self.acquire_advisory_lock()?;
            let current = self.list_accounts()?;
            if let Some(existing) = current
                .iter()
                .find(|p| p.email.eq_ignore_ascii_case(&incoming.email))
            {
                let mut merged = existing.clone();
                for (track, grant) in incoming.grants {
                    if !grant.refresh_token.trim().is_empty() {
                        merged.grants.insert(track, grant);
                    }
                }
                if merged.display_name.is_none() {
                    merged.display_name = incoming.display_name;
                }
                if merged.project_id.is_none() {
                    merged.project_id = incoming.project_id;
                }
                self.save_account_under_lock(&merged)?;
                summary.merged += 1;
            } else {
                if ensure_safe_identifier(&incoming.id, "id").is_err() {
                    incoming.id = Uuid::new_v4().to_string();
                }
                self.save_account_under_lock(&incoming)?;
                summary.imported += 1;
            }
        }

        Ok(summary)
    }
}

fn ensure_safe_identifier(value: &str, label: &str) -> Result<(), String> {
    if value.is_empty()
        || value.len() > 128
        || !value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err(format!("Invalid {} '{}'", label, value));
    }
    Ok(())
}

fn ensure_safe_aux_filename(name: &str) -> Result<(), String> {
    if name.is_empty()
        || name == "."
        || name == ".."
        || name.len() > 96
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    {
        return Err(format!("Invalid vault auxiliary filename '{}'", name));
    }
    Ok(())
}

fn seal_profile_grants(profile: &mut AccountProfile) -> Result<(), String> {
    let ctx = profile.id.clone();
    for grant in profile.grants.values_mut() {
        grant.access_token = cipher::seal_secret(&grant.access_token, &ctx)?;
        grant.refresh_token = cipher::seal_secret(&grant.refresh_token, &ctx)?;
        if let Some(ref id_tok) = grant.id_token {
            grant.id_token = Some(cipher::seal_secret(id_tok, &ctx)?);
        }
    }
    Ok(())
}

fn unseal_profile_grants(profile: &mut AccountProfile) -> Result<(), String> {
    let ctx = profile.id.clone();
    for grant in profile.grants.values_mut() {
        grant.access_token = cipher::open_secret(&grant.access_token, &ctx)?;
        grant.refresh_token = cipher::open_secret(&grant.refresh_token, &ctx)?;
        if let Some(ref id_tok) = grant.id_token {
            grant.id_token = Some(cipher::open_secret(id_tok, &ctx)?);
        }
    }
    Ok(())
}

pub fn write_atomic_private(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let stem = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("record");
    let staging = path.with_file_name(format!(".{}.tmp.{}", stem, Uuid::new_v4().simple()));

    fs::write(&staging, bytes)
        .map_err(|e| format!("Failed writing staging file {:?}: {}", staging, e))?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&staging, fs::Permissions::from_mode(0o600));
    }

    if let Err(rename_err) = fs::rename(&staging, path) {
        let _ = fs::remove_file(&staging);
        fs::write(path, bytes).map_err(|e| {
            format!(
                "Failed writing {:?} after rename error ({}): {}",
                path, rename_err, e
            )
        })?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn sample_grant(rt: &str) -> OAuthGrant {
        OAuthGrant {
            access_token: "ya29.sample_access".into(),
            refresh_token: rt.into(),
            expires_in: 3600,
            expires_at: 1_900_000_000,
            token_type: "Bearer".into(),
            id_token: None,
        }
    }

    #[test]
    fn vault_seals_on_disk_merges_tracks_and_enforces_tombstones() {
        let dir = TempDir::new().unwrap();
        let vault = Vault::open_at(dir.path().to_path_buf()).unwrap();

        let (p1, created) = vault
            .upsert_grant(
                Some("dev@example.com"),
                Some("Dev User".into()),
                Some("proj-1".into()),
                GrantTrack::Standard,
                sample_grant("1//0g_std_secret"),
                None,
                false,
            )
            .unwrap()
            .unwrap();
        assert!(created);

        // Disk payload must NEVER expose plaintext tokens
        let disk_json =
            fs::read_to_string(dir.path().join("accounts").join(format!("{}.json", p1.id)))
                .unwrap();
        assert!(!disk_json.contains("1//0g_std_secret"));
        assert!(disk_json.contains("agsv3:"));

        // Attach Unified track to same email -> merges cleanly
        let (p2, created2) = vault
            .upsert_grant(
                Some("dev@example.com"),
                None,
                None,
                GrantTrack::Unified,
                sample_grant("1//0g_uni_secret"),
                Some(&p1.id),
                false,
            )
            .unwrap()
            .unwrap();
        assert!(!created2);
        assert_eq!(p2.track_labels(), vec!["standard", "unified"]);

        // Remove records tombstone digests -> auto-capture with honor_tombstones=true skips it!
        assert!(vault.remove_account(&p2.id).unwrap());
        let suppressed_try = vault
            .upsert_grant(
                Some("dev@example.com"),
                None,
                None,
                GrantTrack::Unified,
                sample_grant("1//0g_uni_secret"),
                None,
                true,
            )
            .unwrap();
        assert!(suppressed_try.is_none());
    }
}

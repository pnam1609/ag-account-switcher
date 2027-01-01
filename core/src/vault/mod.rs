pub mod cipher;

use crate::domain::{
    token_digest_hex, AccountProfile, GrantTrack, OAuthGrant, QuotaSnapshot, TelemetryIds,
    VaultManifest,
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
            _ => match crate::sandbox::sandbox_root() {
                Some(sb) => sb.join("vault"),
                None => crate::sandbox::resolve_home_dir()
                    .ok_or_else(|| "Unable to determine user home directory".to_string())?
                    .join(DEFAULT_DIR_NAME),
            },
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
        self.acquire_advisory_lock_with_budget(LOCK_WAIT_BUDGET, STALE_LOCK_AGE)
    }

    fn acquire_advisory_lock_with_budget(
        &self,
        wait_budget: Duration,
        stale_age: Duration,
    ) -> Result<AdvisoryLock, String> {
        let lock_file = self.base_dir.join(ADVISORY_LOCK_FILENAME);
        let deadline = Instant::now() + wait_budget;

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
                        .is_some_and(|age| age >= stale_age);
                    if is_stale {
                        let _ = fs::remove_file(&lock_file);
                        continue;
                    }
                    if Instant::now() >= deadline {
                        return Err(format!(
                            "Timed out waiting for active vault lock {:?}",
                            lock_file
                        ));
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
            return Ok(VaultManifest::default());
        }
        let raw = fs::read_to_string(&path)
            .map_err(|e| format!("Failed reading vault manifest {:?}: {}", path, e))?;
        let Ok(parsed) = serde_json::from_str::<VaultManifest>(&raw) else {
            return Ok(VaultManifest {
                version: 0,
                ..VaultManifest::default()
            });
        };
        Ok(parsed)
    }

    fn persist_manifest(&self, manifest: &VaultManifest) -> Result<(), String> {
        let mut normalized = manifest.clone();
        normalized.schema_version = MANIFEST_SCHEMA_V2;
        normalized.version = MANIFEST_SCHEMA_V2;
        let bytes = serde_json::to_vec_pretty(&normalized)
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
        self.load_account_with_meta(profile_id).map(|(p, _)| p)
    }

    fn load_account_with_meta(&self, profile_id: &str) -> Result<(AccountProfile, bool), String> {
        let path = self.profile_file_path(profile_id)?;
        let raw = fs::read_to_string(&path)
            .map_err(|e| format!("Unable to read account '{}': {}", profile_id, e))?;
        parse_and_unseal_account_record(profile_id, &raw)
    }

    fn discover_disk_profile_ids(&self) -> Vec<String> {
        let Ok(entries) = fs::read_dir(self.base_dir.join(PROFILES_DIRNAME)) else {
            return Vec::new();
        };
        let mut ids = Vec::new();
        for entry in entries.flatten() {
            let fname = entry.file_name();
            let fname_str = fname.to_string_lossy();
            if fname_str.starts_with('.') || !fname_str.ends_with(".json") {
                continue;
            }
            let stem = fname_str.trim_end_matches(".json");
            if ensure_safe_identifier(stem, "account_id").is_ok() {
                ids.push(stem.to_string());
            }
        }
        ids.sort();
        ids
    }

    pub fn list_accounts(&self) -> Result<Vec<AccountProfile>, String> {
        let manifest = self.load_manifest()?;
        let disk_ids = self.discover_disk_profile_ids();
        let has_orphan_files = disk_ids
            .iter()
            .any(|disk_id| !manifest.profile_ids.iter().any(|mid| mid == disk_id));

        let mut fast_profiles = Vec::with_capacity(manifest.profile_ids.len());
        let mut saw_legacy_record = false;
        let mut seen_emails = HashSet::with_capacity(manifest.profile_ids.len());
        let mut has_duplicate_email = false;

        for id in &manifest.profile_ids {
            match self.load_account_with_meta(id) {
                Ok((p, was_legacy)) => {
                    saw_legacy_record |= was_legacy;
                    let email_key = p.email.trim().to_ascii_lowercase();
                    if !email_key.is_empty() && !seen_emails.insert(email_key) {
                        has_duplicate_email = true;
                    }
                    fast_profiles.push(p);
                }
                Err(err) => {
                    tracing::warn!(profile_id = %id, error = %err, "Skipping incompatible or corrupted vault entry");
                }
            }
        }

        let manifest_outdated = self.manifest_path().exists()
            && (manifest.schema_version != MANIFEST_SCHEMA_V2
                || manifest.version != MANIFEST_SCHEMA_V2
                || fast_profiles.len() != manifest.profile_ids.len());

        if !has_orphan_files && !saw_legacy_record && !has_duplicate_email && !manifest_outdated {
            return Ok(fast_profiles);
        }

        let _guard = self.acquire_advisory_lock()?;
        self.list_or_reconcile_under_lock()
    }

    fn list_or_reconcile_under_lock(&self) -> Result<Vec<AccountProfile>, String> {
        let mut manifest = self.load_manifest()?;
        let disk_ids = self.discover_disk_profile_ids();
        let manifest_set: HashSet<String> = manifest.profile_ids.iter().cloned().collect();

        let mut ordered_candidates =
            Vec::with_capacity(manifest.profile_ids.len() + disk_ids.len());
        for id in &manifest.profile_ids {
            ordered_candidates.push((id.clone(), false));
        }
        for id in disk_ids {
            if !manifest_set.contains(&id) {
                ordered_candidates.push((id, true));
            }
        }

        let mut survivors: Vec<AccountProfile> = Vec::new();
        let mut dirty_survivor_ids: HashSet<String> = HashSet::new();
        let mut obsolete_file_ids: Vec<String> = Vec::new();
        let mut manifest_changed = self.manifest_path().exists()
            && (manifest.schema_version != MANIFEST_SCHEMA_V2
                || manifest.version != MANIFEST_SCHEMA_V2);

        for (candidate_id, is_orphan) in ordered_candidates {
            let (profile, was_legacy) = match self.load_account_with_meta(&candidate_id) {
                Ok(pair) => pair,
                Err(err) => {
                    tracing::warn!(profile_id = %candidate_id, error = %err, "Skipping unreadable vault entry during reconciliation");
                    manifest_changed = true;
                    continue;
                }
            };

            let digests = profile.all_token_digests();
            if is_orphan
                && !digests.is_empty()
                && digests
                    .iter()
                    .all(|d| is_digest_tombstoned(d, &manifest.tombstone_digests))
            {
                obsolete_file_ids.push(candidate_id);
                manifest_changed = true;
                continue;
            }

            if let Some(existing_idx) = survivors
                .iter()
                .position(|p| p.email.eq_ignore_ascii_case(&profile.email))
            {
                let merged_away_id = profile.id.clone();
                let survivor_id = survivors[existing_idx].id.clone();
                merge_duplicate_profile(&mut survivors[existing_idx], profile);
                dirty_survivor_ids.insert(survivor_id.clone());
                if merged_away_id != survivor_id {
                    obsolete_file_ids.push(merged_away_id.clone());
                    if manifest.last_active_id.as_deref() == Some(merged_away_id.as_str()) {
                        manifest.last_active_id = Some(survivor_id);
                    }
                }
                manifest_changed = true;
            } else {
                if was_legacy || is_orphan {
                    dirty_survivor_ids.insert(profile.id.clone());
                    manifest_changed = true;
                }
                survivors.push(profile);
            }
        }

        for profile in &survivors {
            if dirty_survivor_ids.contains(&profile.id) {
                let path = self.profile_file_path(&profile.id)?;
                let mut sealed_copy = profile.clone();
                seal_profile_grants(&mut sealed_copy)?;
                let bytes = serde_json::to_vec_pretty(&sealed_copy)
                    .map_err(|e| format!("Failed serializing account '{}': {}", profile.id, e))?;
                write_atomic_private(&path, &bytes)?;
            }
        }

        for obsolete_id in &obsolete_file_ids {
            if !survivors.iter().any(|p| &p.id == obsolete_id) {
                if let Ok(path) = self.profile_file_path(obsolete_id) {
                    let _ = fs::remove_file(path);
                }
            }
        }

        let new_ids: Vec<String> = survivors.iter().map(|p| p.id.clone()).collect();
        if manifest.profile_ids != new_ids {
            manifest.profile_ids = new_ids;
            manifest_changed = true;
        }
        if let Some(ref active_id) = manifest.last_active_id {
            if !manifest.profile_ids.iter().any(|id| id == active_id) {
                manifest.last_active_id = manifest.profile_ids.first().cloned();
                manifest_changed = true;
            }
        }
        if manifest_changed || (!survivors.is_empty() && !self.manifest_path().exists()) {
            self.persist_manifest(&manifest)?;
        }

        Ok(survivors)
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
            .retain(|fp| !digests.iter().any(|d| is_single_tombstone_match(d, fp)));
        if manifest.tombstone_digests.len() != before_len {
            changed = true;
        }
        if manifest.schema_version != MANIFEST_SCHEMA_V2 || manifest.version != MANIFEST_SCHEMA_V2 {
            manifest.schema_version = MANIFEST_SCHEMA_V2;
            manifest.version = MANIFEST_SCHEMA_V2;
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
            if is_digest_tombstoned(&digest, &manifest.tombstone_digests) {
                return Ok(None);
            }
        }

        let existing_list = self.list_or_reconcile_under_lock()?;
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
            updated.validation_url = None;
            updated.appeal_url = None;
            if let Some(ref mut q) = updated.quota {
                q.is_forbidden = false;
                q.forbidden_reason = None;
            }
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
                validation_url: None,
                appeal_url: None,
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

        // Validate and unseal any ciphertext envelopes up front BEFORE taking `.vault.lock` or
        // mutating disk state so foreign-machine `agsv3:` payloads fail fast and atomically.
        let mut ready_profiles = Vec::with_capacity(parsed.profiles.len());
        for mut incoming in parsed.profiles {
            if !incoming.email.contains('@') || incoming.grants.is_empty() {
                summary.skipped += 1;
                continue;
            }
            unseal_imported_profile_grants(&mut incoming)?;
            if incoming.grants.is_empty() {
                summary.skipped += 1;
                continue;
            }
            ready_profiles.push(incoming);
        }

        if ready_profiles.is_empty() {
            return Ok(summary);
        }

        let _guard = self.acquire_advisory_lock()?;
        let mut current = self.list_or_reconcile_under_lock()?;
        for mut incoming in ready_profiles {
            if let Some(existing_idx) = current
                .iter()
                .position(|p| p.email.eq_ignore_ascii_case(&incoming.email))
            {
                let mut merged = current[existing_idx].clone();
                for (track, grant) in incoming.grants {
                    if !grant.refresh_token.trim().is_empty() {
                        merged.grants.insert(track, grant);
                    }
                }
                if !merged.grants.contains_key(&merged.preferred_track) {
                    if merged.grants.contains_key(&incoming.preferred_track) {
                        merged.preferred_track = incoming.preferred_track;
                    } else if let Some(&first_track) = merged.grants.keys().next() {
                        merged.preferred_track = first_track;
                    }
                }
                if merged.display_name.is_none() {
                    merged.display_name = incoming.display_name;
                }
                if merged.project_id.is_none() {
                    merged.project_id = incoming.project_id;
                }
                merged.validation_blocked = false;
                merged.banned = false;
                merged.validation_url = None;
                merged.appeal_url = None;
                if let Some(ref mut q) = merged.quota {
                    q.is_forbidden = false;
                    q.forbidden_reason = None;
                }
                self.save_account_under_lock(&merged)?;
                current[existing_idx] = merged;
                summary.merged += 1;
            } else {
                if ensure_safe_identifier(&incoming.id, "id").is_err()
                    || current.iter().any(|p| p.id == incoming.id)
                {
                    incoming.id = Uuid::new_v4().to_string();
                }
                self.save_account_under_lock(&incoming)?;
                current.push(incoming);
                summary.imported += 1;
            }
        }

        Ok(summary)
    }
}

fn default_legacy_bearer() -> String {
    "Bearer".to_string()
}

#[derive(Deserialize)]
struct LegacyV1ChannelGrant {
    access_token: String,
    refresh_token: String,
    #[serde(default)]
    expires_in: i64,
    #[serde(default)]
    expiry_timestamp: i64,
    #[serde(default = "default_legacy_bearer")]
    token_type: String,
    #[serde(default)]
    is_gcp_tos: bool,
    #[serde(default)]
    id_token: Option<String>,
}

#[derive(Deserialize)]
struct LegacyV1Token {
    access_token: String,
    refresh_token: String,
    #[serde(default)]
    expires_in: i64,
    #[serde(default)]
    expiry_timestamp: i64,
    #[serde(default = "default_legacy_bearer")]
    token_type: String,
    #[serde(default)]
    email: Option<String>,
    #[serde(default)]
    project_id: Option<String>,
    #[serde(default)]
    oauth_client_key: Option<String>,
    #[serde(default)]
    is_gcp_tos: bool,
    #[serde(default)]
    id_token: Option<String>,
    #[serde(default)]
    channel_tokens: BTreeMap<String, LegacyV1ChannelGrant>,
}

#[derive(Deserialize)]
struct LegacyV1AccountRecord {
    id: String,
    email: String,
    #[serde(default)]
    name: Option<String>,
    token: LegacyV1Token,
    #[serde(default)]
    device_profile: Option<serde_json::Value>,
    #[serde(default)]
    quota: Option<serde_json::Value>,
    #[serde(default)]
    disabled: bool,
    #[serde(default)]
    banned: bool,
    #[serde(default)]
    validation_blocked: bool,
    #[serde(default)]
    created_at: i64,
    #[serde(default)]
    last_used: i64,
}

fn resolve_legacy_track(raw_key: &str, is_gcp_tos: bool, email: &str) -> GrantTrack {
    let lower = raw_key.trim().to_ascii_lowercase();
    if lower == "antigravity_unified" || lower == "unified" || lower == "2.40" {
        GrantTrack::Unified
    } else if (is_gcp_tos && !crate::spec::is_personal_consumer_email(email))
        || lower == "gcp"
        || lower == "antigravity_gcp"
        || lower == "vertex"
    {
        GrantTrack::EnterpriseGcp
    } else {
        GrantTrack::Standard
    }
}

fn parse_and_unseal_account_record(
    expected_id: &str,
    raw: &str,
) -> Result<(AccountProfile, bool), String> {
    if let Ok(mut v2_profile) = serde_json::from_str::<AccountProfile>(raw) {
        let had_legacy_cipher = raw.contains("ags_enc_v2_");
        unseal_profile_grants(&mut v2_profile)?;
        return Ok((v2_profile, had_legacy_cipher));
    }

    let legacy: LegacyV1AccountRecord = serde_json::from_str(raw)
        .map_err(|e| format!("Invalid account record '{}': {}", expected_id, e))?;

    let id = if ensure_safe_identifier(&legacy.id, "account_id").is_ok() {
        legacy.id
    } else {
        expected_id.to_string()
    };
    let resolved_email = if legacy.email.trim().contains('@') {
        legacy.email.trim().to_string()
    } else {
        legacy
            .token
            .email
            .as_deref()
            .map(str::trim)
            .filter(|s| s.contains('@'))
            .ok_or_else(|| format!("Legacy account '{}' has no valid email", expected_id))?
            .to_string()
    };

    let mut grants: BTreeMap<GrantTrack, OAuthGrant> = BTreeMap::new();
    for (ch_key, ch_val) in legacy.token.channel_tokens {
        let rt = cipher::open_secret(&ch_val.refresh_token, &id)?;
        if rt.trim().is_empty() {
            continue;
        }
        let at = cipher::open_secret(&ch_val.access_token, &id).unwrap_or_default();
        let id_tok = ch_val
            .id_token
            .and_then(|s| cipher::open_secret(&s, &id).ok())
            .filter(|s| !s.trim().is_empty());
        let track = resolve_legacy_track(&ch_key, ch_val.is_gcp_tos, &resolved_email);
        grants.insert(
            track,
            OAuthGrant {
                access_token: at,
                refresh_token: rt,
                expires_in: ch_val.expires_in,
                expires_at: ch_val.expiry_timestamp,
                token_type: ch_val.token_type,
                id_token: id_tok,
            },
        );
    }

    let primary_track = resolve_legacy_track(
        legacy
            .token
            .oauth_client_key
            .as_deref()
            .unwrap_or("standard"),
        legacy.token.is_gcp_tos,
        &resolved_email,
    );
    let primary_rt = cipher::open_secret(&legacy.token.refresh_token, &id)?;
    if !primary_rt.trim().is_empty() {
        let primary_at = cipher::open_secret(&legacy.token.access_token, &id).unwrap_or_default();
        let primary_id_tok = legacy
            .token
            .id_token
            .and_then(|s| cipher::open_secret(&s, &id).ok())
            .filter(|s| !s.trim().is_empty());
        let replace_primary = match grants.get(&primary_track) {
            None => true,
            Some(existing) => legacy.token.expiry_timestamp >= existing.expires_at,
        };
        if replace_primary {
            grants.insert(
                primary_track,
                OAuthGrant {
                    access_token: primary_at,
                    refresh_token: primary_rt,
                    expires_in: legacy.token.expires_in,
                    expires_at: legacy.token.expiry_timestamp,
                    token_type: legacy.token.token_type,
                    id_token: primary_id_tok,
                },
            );
        }
    }

    if grants.is_empty() {
        return Err(format!(
            "Legacy account '{}' contains no valid refresh tokens",
            expected_id
        ));
    }

    let preferred_track = if grants.contains_key(&primary_track) {
        primary_track
    } else if grants.contains_key(&GrantTrack::Unified) {
        GrantTrack::Unified
    } else {
        *grants.keys().next().unwrap_or(&GrantTrack::Standard)
    };

    let telemetry = legacy
        .device_profile
        .and_then(|v| serde_json::from_value::<TelemetryIds>(v).ok());
    let quota = legacy
        .quota
        .and_then(|v| serde_json::from_value::<QuotaSnapshot>(v).ok());

    let profile = AccountProfile {
        id,
        email: resolved_email,
        display_name: legacy.name.filter(|s| !s.trim().is_empty()),
        project_id: legacy.token.project_id.filter(|s| !s.trim().is_empty()),
        preferred_track,
        grants,
        telemetry,
        quota,
        disabled: legacy.disabled,
        banned: legacy.banned,
        validation_blocked: legacy.validation_blocked,
        validation_url: None,
        appeal_url: None,
        created_at: legacy.created_at,
        last_used: legacy.last_used,
    };

    Ok((profile, true))
}

fn is_single_tombstone_match(digest: &str, tombstone: &str) -> bool {
    !digest.is_empty()
        && !tombstone.is_empty()
        && (digest == tombstone
            || (tombstone.len() >= 12 && digest.starts_with(tombstone))
            || (digest.len() >= 12 && tombstone.starts_with(digest)))
}

fn is_digest_tombstoned(digest: &str, tombstones: &[String]) -> bool {
    tombstones
        .iter()
        .any(|fp| is_single_tombstone_match(digest, fp))
}

fn merge_duplicate_profile(survivor: &mut AccountProfile, incoming: AccountProfile) {
    for (track, inc_grant) in incoming.grants {
        if inc_grant.refresh_token.trim().is_empty() {
            continue;
        }
        let should_replace = match survivor.grants.get(&track) {
            None => true,
            Some(existing) => {
                existing.refresh_token.trim().is_empty()
                    || inc_grant.expires_at > existing.expires_at
            }
        };
        if should_replace {
            survivor.grants.insert(track, inc_grant);
        }
    }

    if !survivor.grants.contains_key(&survivor.preferred_track) {
        if survivor.grants.contains_key(&incoming.preferred_track) {
            survivor.preferred_track = incoming.preferred_track;
        } else if let Some(&first_track) = survivor.grants.keys().next() {
            survivor.preferred_track = first_track;
        }
    } else if incoming.preferred_track == GrantTrack::Unified
        && survivor.grants.contains_key(&GrantTrack::Unified)
    {
        survivor.preferred_track = GrantTrack::Unified;
    }

    if survivor
        .display_name
        .as_deref()
        .map(str::trim)
        .unwrap_or_default()
        .is_empty()
    {
        survivor.display_name = incoming.display_name.filter(|s| !s.trim().is_empty());
    }
    if survivor
        .project_id
        .as_deref()
        .map(str::trim)
        .unwrap_or_default()
        .is_empty()
    {
        survivor.project_id = incoming.project_id.filter(|s| !s.trim().is_empty());
    }
    if survivor.telemetry.is_none() {
        survivor.telemetry = incoming.telemetry;
    }
    match (&survivor.quota, incoming.quota) {
        (None, Some(q)) => survivor.quota = Some(q),
        (Some(cur), Some(inc_q)) if inc_q.last_updated > cur.last_updated => {
            survivor.quota = Some(inc_q);
        }
        _ => {}
    }

    if incoming.created_at > 0
        && (survivor.created_at <= 0 || incoming.created_at < survivor.created_at)
    {
        survivor.created_at = incoming.created_at;
    }
    if incoming.last_used > survivor.last_used {
        survivor.last_used = incoming.last_used;
    }
    survivor.disabled &= incoming.disabled;
    survivor.banned &= incoming.banned;
    survivor.validation_blocked &= incoming.validation_blocked;
    if !survivor.validation_blocked {
        survivor.validation_url = None;
    } else if survivor.validation_url.is_none() {
        survivor.validation_url = incoming.validation_url;
    }
    if !survivor.banned {
        survivor.appeal_url = None;
    } else if survivor.appeal_url.is_none() {
        survivor.appeal_url = incoming.appeal_url;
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

fn unseal_imported_profile_grants(profile: &mut AccountProfile) -> Result<(), String> {
    let ctx = profile.id.clone();
    for (track, grant) in &mut profile.grants {
        if cipher::is_cipher_envelope(&grant.refresh_token) {
            grant.refresh_token = cipher::open_secret(&grant.refresh_token, &ctx).map_err(|e| {
                format!(
                    "Cannot decrypt sealed {} refresh_token for '{}' (encrypted on another machine or corrupted): {}",
                    track.as_label(),
                    profile.email,
                    e
                )
            })?;
        }
        if cipher::is_cipher_envelope(&grant.access_token) {
            grant.access_token = cipher::open_secret(&grant.access_token, &ctx).map_err(|e| {
                format!(
                    "Cannot decrypt sealed {} access_token for '{}' (encrypted on another machine or corrupted): {}",
                    track.as_label(),
                    profile.email,
                    e
                )
            })?;
        }
        if let Some(ref id_tok) = grant.id_token {
            if cipher::is_cipher_envelope(id_tok) {
                let unsealed_id = cipher::open_secret(id_tok, &ctx).map_err(|e| {
                    format!(
                        "Cannot decrypt sealed {} id_token for '{}' (encrypted on another machine or corrupted): {}",
                        track.as_label(),
                        profile.email,
                        e
                    )
                })?;
                grant.id_token = (!unsealed_id.trim().is_empty()).then_some(unsealed_id);
            }
        }
    }
    profile
        .grants
        .retain(|_, g| !g.refresh_token.trim().is_empty());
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

    #[test]
    fn vault_auto_migrates_legacy_v1_accounts_merges_duplicates_and_writes_backward_compat_manifest(
    ) {
        let dir = TempDir::new().unwrap();
        let vault = Vault::open_at(dir.path().to_path_buf()).unwrap();

        // Simulate partial v2 auto-capture (`index.json` written without `"version"`, 1 Standard capture)
        let (v2_captured, _) = vault
            .upsert_grant(
                Some("hero@gmail.com"),
                None,
                None,
                GrantTrack::Standard,
                OAuthGrant {
                    access_token: "ya29.fresh_v2".into(),
                    refresh_token: "1//0g_fresh_std".into(),
                    expires_in: 3600,
                    expires_at: 1_950_000_000,
                    token_type: "Bearer".into(),
                    id_token: None,
                },
                None,
                false,
            )
            .unwrap()
            .unwrap();

        // Simulate pre-upgrade `index.json` lacking `"version"` (like commit 7c7f7b4 wrote)
        let v2_only_index = serde_json::json!({
            "schema_version": 2,
            "profile_ids": [v2_captured.id],
            "last_active_id": v2_captured.id,
            "tombstone_digests": [&token_digest_hex("1//0g_deleted_orphan")[..12]]
        });
        fs::write(
            dir.path().join("index.json"),
            serde_json::to_vec_pretty(&v2_only_index).unwrap(),
        )
        .unwrap();

        // Write 3 orphaned legacy `v1` (`ags_enc_v2_`) account files into `accounts/`:
        // (a) `legacy-hero`: same email as `v2_captured`, holding BOTH Unified + Standard channel_tokens & quota!
        let legacy_hero = serde_json::json!({
            "id": "legacy-hero",
            "email": "hero@gmail.com",
            "name": "Hero User",
            "token": {
                "access_token": cipher::seal_legacy_v1_for_test("ya29.old_uni"),
                "refresh_token": cipher::seal_legacy_v1_for_test("1//0g_hero_uni"),
                "expires_in": 3600,
                "expiry_timestamp": 1_910_000_000,
                "token_type": "Bearer",
                "email": "hero@gmail.com",
                "project_id": "hero-proj",
                "oauth_client_key": "antigravity_unified",
                "is_gcp_tos": false,
                "id_token": cipher::seal_legacy_v1_for_test("eyJ.legacy_id"),
                "channel_tokens": {
                    "antigravity_enterprise": {
                        "access_token": cipher::seal_legacy_v1_for_test("ya29.older_std"),
                        "refresh_token": cipher::seal_legacy_v1_for_test("1//0g_older_std"),
                        "expires_in": 3600,
                        "expiry_timestamp": 1_900_000_000,
                        "token_type": "Bearer",
                        "is_gcp_tos": false,
                        "id_token": cipher::seal_legacy_v1_for_test("eyJ.std_id")
                    },
                    "antigravity_unified": {
                        "access_token": cipher::seal_legacy_v1_for_test("ya29.old_uni"),
                        "refresh_token": cipher::seal_legacy_v1_for_test("1//0g_hero_uni"),
                        "expires_in": 3600,
                        "expiry_timestamp": 1_910_000_000,
                        "token_type": "Bearer",
                        "is_gcp_tos": false,
                        "id_token": cipher::seal_legacy_v1_for_test("eyJ.uni_id")
                    }
                }
            },
            "device_profile": {
                "machine_id": "m1",
                "mac_machine_id": "m2",
                "dev_device_id": "d1",
                "sqm_id": "{SQM}"
            },
            "quota": {
                "groups": [{
                    "display_name": "Gemini",
                    "buckets": [{
                        "bucket_id": "5h",
                        "window": "5h",
                        "remaining_fraction": 0.83,
                        "reset_time": "2026-12-31T15:00:00Z",
                        "display_name": "5h"
                    }]
                }],
                "last_updated": 1_910_000_000,
                "is_forbidden": false,
                "subscription_tier": "ULTRA"
            },
            "disabled": false,
            "banned": false,
            "validation_blocked": false,
            "created_at": 1_800_000_000,
            "last_used": 1_910_000_000
        });
        fs::write(
            dir.path().join("accounts").join("legacy-hero.json"),
            serde_json::to_vec_pretty(&legacy_hero).unwrap(),
        )
        .unwrap();

        // (b) `legacy-standby`: standalone orphan v1 account that was missing from v2 index.json
        let legacy_standby = serde_json::json!({
            "id": "legacy-standby",
            "email": "standby@gmail.com",
            "name": "Standby Pro",
            "token": {
                "access_token": cipher::seal_legacy_v1_for_test("ya29.standby"),
                "refresh_token": cipher::seal_legacy_v1_for_test("1//0g_standby_rt"),
                "expires_in": 3600,
                "expiry_timestamp": 1_920_000_000,
                "token_type": "Bearer",
                "email": "standby@gmail.com",
                "project_id": "standby-proj",
                "oauth_client_key": "antigravity_enterprise",
                "is_gcp_tos": false,
                "id_token": cipher::seal_legacy_v1_for_test("eyJ.standby_id")
            },
            "disabled": false,
            "banned": false,
            "validation_blocked": false,
            "created_at": 1_850_000_000,
            "last_used": 1_890_000_000
        });
        fs::write(
            dir.path().join("accounts").join("legacy-standby.json"),
            serde_json::to_vec_pretty(&legacy_standby).unwrap(),
        )
        .unwrap();

        // (c) `legacy-deleted`: orphan matching a 12-char legacy tombstone -> MUST NOT resurrect!
        let legacy_deleted = serde_json::json!({
            "id": "legacy-deleted",
            "email": "deleted@gmail.com",
            "token": {
                "access_token": cipher::seal_legacy_v1_for_test("ya29.deleted"),
                "refresh_token": cipher::seal_legacy_v1_for_test("1//0g_deleted_orphan"),
                "expires_in": 3600,
                "expiry_timestamp": 1_900_000_000,
                "token_type": "Bearer"
            },
            "created_at": 1_800_000_000,
            "last_used": 1_800_000_000
        });
        fs::write(
            dir.path().join("accounts").join("legacy-deleted.json"),
            serde_json::to_vec_pretty(&legacy_deleted).unwrap(),
        )
        .unwrap();

        // Calling `list_accounts()` MUST recover & merge all non-tombstoned accounts into `agsv3:`!
        let accounts = vault.list_accounts().unwrap();
        assert_eq!(accounts.len(), 2);

        let hero = accounts
            .iter()
            .find(|a| a.email == "hero@gmail.com")
            .unwrap();
        assert_eq!(hero.id, v2_captured.id);
        assert_eq!(hero.display_name.as_deref(), Some("Hero User"));
        assert_eq!(hero.project_id.as_deref(), Some("hero-proj"));
        assert_eq!(hero.preferred_track, GrantTrack::Unified);
        // Kept fresher v2 Standard refresh_token AND recovered legacy Unified refresh_token + quota!
        assert_eq!(
            hero.grant(GrantTrack::Standard).unwrap().refresh_token,
            "1//0g_fresh_std"
        );
        assert_eq!(
            hero.grant(GrantTrack::Unified).unwrap().refresh_token,
            "1//0g_hero_uni"
        );
        assert_eq!(
            hero.quota.as_ref().unwrap().subscription_tier.as_deref(),
            Some("ULTRA")
        );

        let standby = accounts
            .iter()
            .find(|a| a.email == "standby@gmail.com")
            .unwrap();
        assert_eq!(standby.id, "legacy-standby");
        assert_eq!(
            standby.grant(GrantTrack::Standard).unwrap().refresh_token,
            "1//0g_standby_rt"
        );

        // Merged duplicate and tombstoned orphan files MUST be cleaned up, and standby re-sealed as `agsv3:`
        assert!(!dir
            .path()
            .join("accounts")
            .join("legacy-hero.json")
            .exists());
        assert!(!dir
            .path()
            .join("accounts")
            .join("legacy-deleted.json")
            .exists());
        let standby_disk =
            fs::read_to_string(dir.path().join("accounts").join("legacy-standby.json")).unwrap();
        assert!(standby_disk.contains("agsv3:"));
        assert!(!standby_disk.contains("ags_enc_v2_"));
        assert!(!standby_disk.contains("1//0g_standby_rt"));

        // Persisted `index.json` MUST contain BOTH `"schema_version": 2` and `"version": 2`!
        let manifest_raw = fs::read_to_string(dir.path().join("index.json")).unwrap();
        let manifest_val: serde_json::Value = serde_json::from_str(&manifest_raw).unwrap();
        assert_eq!(manifest_val["schema_version"].as_u64(), Some(2));
        assert_eq!(manifest_val["version"].as_u64(), Some(2));
    }

    #[test]
    fn advisory_lock_never_steals_live_lock_on_timeout_but_recovers_stale_lock() {
        let dir = TempDir::new().unwrap();
        let vault = Vault::open_at(dir.path().to_path_buf()).unwrap();
        let lock_path = dir.path().join(ADVISORY_LOCK_FILENAME);

        // 1. Live lock (< STALE_LOCK_AGE) MUST NOT be deleted or stolen when wait budget expires
        let live_guard = vault.acquire_advisory_lock().unwrap();
        assert!(lock_path.is_file());

        let err = vault
            .acquire_advisory_lock_with_budget(Duration::from_millis(45), STALE_LOCK_AGE)
            .err()
            .expect("Contended live lock must time out cleanly without stealing");
        assert!(err.contains("Timed out waiting for active vault lock"));
        assert!(
            lock_path.is_file(),
            "Active .vault.lock must remain untouched on timeout"
        );

        drop(live_guard);
        assert!(!lock_path.is_file());

        // 2. Orphaned lock (>= stale_age) is recovered cleanly
        fs::write(&lock_path, b"").unwrap();
        std::thread::sleep(Duration::from_millis(30));
        let recovered = vault
            .acquire_advisory_lock_with_budget(Duration::from_millis(60), Duration::from_millis(10))
            .expect("Stale lock must be recovered");
        assert!(lock_path.is_file());
        drop(recovered);
        assert!(!lock_path.is_file());
    }

    #[test]
    fn import_archive_rejects_foreign_agsv3_atomically_and_clears_tombstones_on_reimport() {
        let dir = TempDir::new().unwrap();
        let vault = Vault::open_at(dir.path().to_path_buf()).unwrap();

        let (alice, _) = vault
            .upsert_grant(
                Some("alice@example.com"),
                Some("Alice".into()),
                None,
                GrantTrack::Unified,
                sample_grant("1//0g_alice_valid_rt"),
                None,
                false,
            )
            .unwrap()
            .unwrap();
        let (bob_deleted, _) = vault
            .upsert_grant(
                Some("bob@example.com"),
                Some("Bob".into()),
                None,
                GrantTrack::Standard,
                sample_grant("1//0g_bob_deleted_rt"),
                None,
                false,
            )
            .unwrap()
            .unwrap();

        let backup_path = dir.path().join("portable-backup.json");
        let exported = vault.export_archive(&backup_path).unwrap();
        assert_eq!(exported.count, 2);

        // Delete Bob -> Bob's token digest is tombstoned against passive auto-capture
        assert!(vault.remove_account(&bob_deleted.id).unwrap());
        assert_eq!(vault.suppressed_fingerprints().len(), 1);
        assert!(vault
            .upsert_grant(
                Some("bob@example.com"),
                None,
                None,
                GrantTrack::Standard,
                sample_grant("1//0g_bob_deleted_rt"),
                None,
                true,
            )
            .unwrap()
            .is_none());

        // 1. Archive containing a foreign-machine `agsv3:` ciphertext MUST fail with an explicit
        // error and NEVER overwrite Alice's valid account with undecryptable ciphertext!
        let foreign_ct = cipher::seal_with_custom_hw_for_test(
            "1//0g_foreign_machine_rt",
            &alice.id,
            "different-workstation-hardware-uid",
        );
        let bad_archive_path = dir.path().join("foreign-sealed-backup.json");
        let bad_archive = serde_json::json!({
            "magic": ARCHIVE_MAGIC,
            "exported_at": 1_798_000_000,
            "profiles": [{
                "id": alice.id,
                "email": "alice@example.com",
                "preferred_track": "unified",
                "grants": {
                    "unified": {
                        "access_token": "ya29.ok",
                        "refresh_token": foreign_ct,
                        "expires_in": 3600,
                        "expires_at": 1_950_000_000,
                        "token_type": "Bearer"
                    }
                },
                "created_at": 1_700_000_000,
                "last_used": 1_700_000_000
            }]
        });
        fs::write(
            &bad_archive_path,
            serde_json::to_vec_pretty(&bad_archive).unwrap(),
        )
        .unwrap();

        let err = vault.import_archive(&bad_archive_path).unwrap_err();
        assert!(err.contains("Cannot decrypt sealed unified refresh_token for 'alice@example.com'"));
        assert_eq!(
            vault
                .load_account(&alice.id)
                .unwrap()
                .grant(GrantTrack::Unified)
                .unwrap()
                .refresh_token,
            "1//0g_alice_valid_rt",
            "Failed import must leave Alice's existing vault record completely intact"
        );

        // 2. Valid portable backup import succeeds under a single lock and clears Bob's tombstone!
        let summary = vault.import_archive(&backup_path).unwrap();
        assert_eq!(summary.imported, 1);
        assert_eq!(summary.merged, 1);
        assert_eq!(summary.skipped, 0);
        assert!(
            vault.suppressed_fingerprints().is_empty(),
            "Explicit import-backup must remove restored account's tombstone digest"
        );

        // 3. Explicit re-addition (`honor_tombstones = false`, used by add-token / oauth-login)
        // also removes tombstones even when stored as a full 64-char SHA-256 or 16-char digest!
        let restored_bob = vault
            .list_accounts()
            .unwrap()
            .into_iter()
            .find(|p| p.email == "bob@example.com")
            .unwrap();
        assert!(vault.remove_account(&restored_bob.id).unwrap());
        assert_eq!(vault.suppressed_fingerprints().len(), 1);

        let (_, created_again) = vault
            .upsert_grant(
                Some("bob@example.com"),
                Some("Bob Re-Added".into()),
                None,
                GrantTrack::Standard,
                sample_grant("1//0g_bob_deleted_rt"),
                None,
                false,
            )
            .unwrap()
            .unwrap();
        assert!(created_again);
        assert!(vault.suppressed_fingerprints().is_empty());
    }
}

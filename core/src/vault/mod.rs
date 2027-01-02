pub mod cipher;

use crate::domain::{
    token_digest_hex, AccountProfile, GrantTrack, OAuthGrant, QuotaSnapshot, TelemetryIds,
    VaultManifest,
};
use cipher::{
    BackupPassphrase, PortableCipherError, PortableEncryptedArchiveV3, ARCHIVE_MAGIC_V3_ENCRYPTED,
    MACHINE_SEED_FILENAME,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};
use uuid::Uuid;
use zeroize::Zeroizing;

const DEFAULT_DIR_NAME: &str = ".antigravity-switcher";
const MANIFEST_FILENAME: &str = "index.json";
const PROFILES_DIRNAME: &str = "accounts";
const ADVISORY_LOCK_FILENAME: &str = ".vault.lock";
const MANIFEST_SCHEMA_V2: u32 = 2;
const TOMBSTONE_CAP: usize = 200;
const LOCK_WAIT_BUDGET: Duration = Duration::from_secs(3);
const STALE_LOCK_AGE: Duration = Duration::from_secs(15);

const ARCHIVE_MAGIC_V2: &str = "ag-account-switcher-archive-v2";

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
    pub encrypted: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ArchiveError {
    WeakPassphrase(String),
    PassphraseRequired(String),
    InvalidPassphrase(String),
    IoOrFormat(String),
}

impl ArchiveError {
    pub fn message(&self) -> &str {
        match self {
            Self::WeakPassphrase(m)
            | Self::PassphraseRequired(m)
            | Self::InvalidPassphrase(m)
            | Self::IoOrFormat(m) => m,
        }
    }
}

impl std::fmt::Display for ArchiveError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.message())
    }
}

impl From<PortableCipherError> for ArchiveError {
    fn from(err: PortableCipherError) -> Self {
        match err {
            PortableCipherError::WeakPassphrase(m) => Self::WeakPassphrase(m),
            PortableCipherError::PassphraseRequired(m) => Self::PassphraseRequired(m),
            PortableCipherError::AuthenticationFailed(m) => Self::InvalidPassphrase(m),
            PortableCipherError::InvalidFormat(m) => Self::IoOrFormat(m),
        }
    }
}

#[derive(Debug, Deserialize)]
struct ArchiveMagicPeek {
    magic: String,
}

#[derive(Debug, Serialize, Deserialize)]
struct PortableArchivePayload {
    exported_at: i64,
    profiles: Vec<AccountProfile>,
}

#[derive(Debug, Serialize, Deserialize)]
struct PortableArchiveV2 {
    magic: String,
    exported_at: i64,
    profiles: Vec<AccountProfile>,
}

struct AdvisoryLock {
    lock_file: PathBuf,
    owner_token: String,
}

impl Drop for AdvisoryLock {
    fn drop(&mut self) {
        if let Ok(contents) = fs::read_to_string(&self.lock_file) {
            if contents == self.owner_token {
                let _ = fs::remove_file(&self.lock_file);
            }
        }
    }
}

fn acquire_advisory_lock_at(
    base_dir: &Path,
    wait_budget: Duration,
    stale_age: Duration,
) -> Result<AdvisoryLock, String> {
    let lock_file = base_dir.join(ADVISORY_LOCK_FILENAME);
    let deadline = Instant::now() + wait_budget;
    let owner_token = format!("{}:{}", std::process::id(), Uuid::new_v4().simple());

    loop {
        let mut open_opts = OpenOptions::new();
        open_opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            open_opts.mode(0o600);
        }
        match open_opts.open(&lock_file) {
            Ok(mut file) => {
                if let Err(e) = file
                    .write_all(owner_token.as_bytes())
                    .and_then(|()| file.flush())
                {
                    drop(file);
                    let _ = fs::remove_file(&lock_file);
                    return Err(format!(
                        "Unable to write owner token to vault lock {:?}: {}",
                        lock_file, e
                    ));
                }
                return Ok(AdvisoryLock {
                    lock_file,
                    owner_token,
                });
            }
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

fn read_existing_machine_seed(seed_path: &Path) -> Result<Option<Zeroizing<String>>, String> {
    let raw = match fs::read_to_string(seed_path) {
        Ok(contents) => Zeroizing::new(contents),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(err) => {
            return Err(format!(
                "Refusing to overwrite unreadable vault machine seed {:?}: {}",
                seed_path, err
            ));
        }
    };
    let trimmed = raw.trim();
    if trimmed.len() < 32 || !trimmed.bytes().all(|b| b.is_ascii_graphic()) {
        return Err(format!(
            "Refusing to overwrite corrupted or invalid vault machine seed {:?}",
            seed_path
        ));
    }
    Ok(Some(Zeroizing::new(trimmed.to_string())))
}

fn load_or_create_machine_seed(base_dir: &Path) -> Result<Zeroizing<String>, String> {
    let seed_path = base_dir.join(MACHINE_SEED_FILENAME);
    if let Some(existing) = read_existing_machine_seed(&seed_path)? {
        return Ok(existing);
    }

    let _guard = acquire_advisory_lock_at(base_dir, LOCK_WAIT_BUDGET, STALE_LOCK_AGE)?;
    if let Some(existing) = read_existing_machine_seed(&seed_path)? {
        return Ok(existing);
    }

    let generated = cipher::generate_random_machine_seed_hex();
    write_atomic_private(&seed_path, generated.as_bytes())?;
    Ok(generated)
}

/// Encrypted local account vault backed by `~/.antigravity-switcher/` (or `AG_SWITCHER_VAULT_DIR`).
pub struct Vault {
    base_dir: PathBuf,
    key_seed: Zeroizing<String>,
    is_fallback_seed: bool,
}

impl std::fmt::Debug for Vault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Vault")
            .field("base_dir", &self.base_dir)
            .field("key_seed", &"[REDACTED]")
            .field("is_fallback_seed", &self.is_fallback_seed)
            .finish()
    }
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
        Self::open_at_with_machine_uid(base_dir, cipher::resolve_live_machine_uid())
    }

    /// Open a vault at `base_dir` with an explicit hardware UID (`Some(uid)`) or simulated
    /// missing/headless hardware UID (`None` -> reads or creates `<base_dir>/.machine-seed`).
    pub fn open_at_with_machine_uid(
        base_dir: PathBuf,
        hw_uid: Option<String>,
    ) -> Result<Self, String> {
        fs::create_dir_all(base_dir.join(PROFILES_DIRNAME))
            .map_err(|e| format!("Failed creating vault directory {:?}: {}", base_dir, e))?;
        match hw_uid {
            Some(uid) if !uid.trim().is_empty() => Ok(Self {
                base_dir,
                key_seed: Zeroizing::new(uid),
                is_fallback_seed: false,
            }),
            _ => {
                let seed = load_or_create_machine_seed(&base_dir)?;
                Ok(Self {
                    base_dir,
                    key_seed: seed,
                    is_fallback_seed: true,
                })
            }
        }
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
        acquire_advisory_lock_at(&self.base_dir, wait_budget, stale_age)
    }

    fn load_manifest_with_status(&self) -> Result<(VaultManifest, bool), String> {
        let path = self.manifest_path();
        if !path.exists() {
            return Ok((VaultManifest::default(), false));
        }
        let raw = fs::read_to_string(&path)
            .map_err(|e| format!("Failed reading vault manifest {:?}: {}", path, e))?;
        match serde_json::from_str::<VaultManifest>(&raw) {
            Ok(parsed) => Ok((parsed, false)),
            Err(err) => {
                tracing::warn!(
                    path = ?path,
                    error = %err,
                    "Vault manifest index.json is corrupted; recovering from disk profiles"
                );
                Ok((
                    VaultManifest {
                        version: 0,
                        ..VaultManifest::default()
                    },
                    true,
                ))
            }
        }
    }

    fn preserve_corrupt_manifest_once_under_lock(&self) {
        let src = self.manifest_path();
        let dst = self.base_dir.join(format!("{}.corrupt", MANIFEST_FILENAME));
        if src.is_file() && !dst.exists() {
            if let Ok(bytes) = fs::read(&src) {
                let _ = write_atomic_private(&dst, &bytes);
            }
        }
    }

    fn load_manifest_for_mutation_under_lock(&self) -> Result<(VaultManifest, bool), String> {
        let (mut manifest, was_corrupt) = self.load_manifest_with_status()?;
        if was_corrupt {
            self.preserve_corrupt_manifest_once_under_lock();
            manifest.profile_ids = self.discover_disk_profile_ids();
        }
        Ok((manifest, was_corrupt))
    }

    pub fn load_manifest(&self) -> Result<VaultManifest, String> {
        self.load_manifest_with_status().map(|(m, _)| m)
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
        parse_and_unseal_account_record(profile_id, &raw, &self.key_seed, self.is_fallback_seed)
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
        let (mut manifest, was_corrupt) = self.load_manifest_with_status()?;
        if was_corrupt {
            self.preserve_corrupt_manifest_once_under_lock();
        }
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
        let mut manifest_changed = was_corrupt
            || (self.manifest_path().exists()
                && (manifest.schema_version != MANIFEST_SCHEMA_V2
                    || manifest.version != MANIFEST_SCHEMA_V2));

        for (candidate_id, is_orphan) in ordered_candidates {
            let (profile, was_legacy) = match self.load_account_with_meta(&candidate_id) {
                Ok(pair) => pair,
                Err(err) => {
                    tracing::warn!(profile_id = %candidate_id, error = %err, "Skipping unreadable vault entry during reconciliation");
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
                .position(|p| p.email.trim().eq_ignore_ascii_case(profile.email.trim()))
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
                seal_profile_grants(&mut sealed_copy, &self.key_seed)?;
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
        seal_profile_grants(&mut sealed_copy, &self.key_seed)?;
        let bytes = serde_json::to_vec_pretty(&sealed_copy)
            .map_err(|e| format!("Failed serializing account '{}': {}", profile.id, e))?;
        write_atomic_private(&path, &bytes)?;

        let (mut manifest, was_corrupt) = self.load_manifest_for_mutation_under_lock()?;
        let mut changed = was_corrupt;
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
        let (manifest, was_corrupt) = self.load_manifest_with_status()?;
        if (!was_corrupt && !manifest.profile_ids.iter().any(|id| id == &profile.id))
            || !self.profile_file_path(&profile.id)?.is_file()
        {
            return Ok(false);
        }
        self.save_account_under_lock(profile)?;
        Ok(true)
    }

    pub fn last_active_account_id(&self) -> Option<String> {
        self.load_manifest().ok().and_then(|m| m.last_active_id)
    }

    pub fn set_last_active_account(&self, profile_id: &str) -> Result<(), String> {
        let _guard = self.acquire_advisory_lock()?;
        let (mut manifest, _) = self.load_manifest_for_mutation_under_lock()?;
        if manifest.profile_ids.iter().any(|id| id == profile_id) {
            manifest.last_active_id = Some(profile_id.to_string());
            self.persist_manifest(&manifest)?;
        }
        Ok(())
    }

    pub fn remove_account(&self, profile_id: &str) -> Result<bool, String> {
        let _guard = self.acquire_advisory_lock()?;
        let path = self.profile_file_path(profile_id)?;
        let (mut manifest, _) = self.load_manifest_for_mutation_under_lock()?;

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
    #[expect(
        clippy::too_many_arguments,
        reason = "Vault grant upsert maps directly to OAuth, token, and auto-capture call sites"
    )]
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
                if !existing_list[idx].email.trim().eq_ignore_ascii_case(em) {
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
                .position(|p| p.email.trim().eq_ignore_ascii_case(em))
        } else {
            None
        };

        let now = chrono::Utc::now().timestamp();
        if let Some(idx) = matched_idx {
            let mut updated = existing_list[idx].clone();
            updated.email = updated.email.trim().to_string();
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
                tier_checked_at: None,
                tier_id_checked: false,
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

    pub fn with_locked_aux_file<T, F>(&self, name: &str, f: F) -> Result<T, String>
    where
        F: FnOnce(Option<Vec<u8>>) -> Result<(Option<Vec<u8>>, T), String>,
    {
        ensure_safe_aux_filename(name)?;
        let _guard = self.acquire_advisory_lock()?;
        let target = self.base_dir.join(name);
        let existing = if target.exists() {
            Some(
                fs::read(&target)
                    .map_err(|e| format!("Failed reading aux file {:?}: {}", target, e))?,
            )
        } else {
            None
        };
        let (maybe_next, out) = f(existing)?;
        if let Some(next_bytes) = maybe_next {
            write_atomic_private(&target, &next_bytes)?;
        }
        Ok(out)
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

    pub fn export_archive(
        &self,
        destination: &Path,
        passphrase: &BackupPassphrase,
    ) -> Result<ArchiveExportReport, ArchiveError> {
        cipher::validate_backup_passphrase(passphrase.as_str())?;

        let profiles = self.list_accounts().map_err(ArchiveError::IoOrFormat)?;
        let count = profiles.len();
        let payload = PortableArchivePayload {
            exported_at: chrono::Utc::now().timestamp(),
            profiles,
        };
        let plaintext_json = Zeroizing::new(serde_json::to_vec(&payload).map_err(|e| {
            ArchiveError::IoOrFormat(format!("Failed encoding backup payload: {}", e))
        })?);
        let encrypted = cipher::seal_portable_payload(&plaintext_json, passphrase)?;
        drop(plaintext_json);

        if let Some(parent) = destination.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent).map_err(|e| {
                    ArchiveError::IoOrFormat(format!(
                        "Failed creating backup folder {:?}: {}",
                        parent, e
                    ))
                })?;
            }
        }
        let bytes = serde_json::to_vec_pretty(&encrypted).map_err(|e| {
            ArchiveError::IoOrFormat(format!("Failed encoding encrypted backup archive: {}", e))
        })?;
        write_atomic_private(destination, &bytes).map_err(ArchiveError::IoOrFormat)?;
        Ok(ArchiveExportReport {
            path: destination.to_string_lossy().to_string(),
            count,
            encrypted: true,
        })
    }

    pub fn import_archive(
        &self,
        source: &Path,
        passphrase: Option<&BackupPassphrase>,
    ) -> Result<ArchiveSummary, ArchiveError> {
        let raw = fs::read_to_string(source).map_err(|e| {
            ArchiveError::IoOrFormat(format!("Failed reading backup {:?}: {}", source, e))
        })?;
        let peek: ArchiveMagicPeek = serde_json::from_str(&raw).map_err(|e| {
            ArchiveError::IoOrFormat(format!("Invalid backup archive {:?}: {}", source, e))
        })?;

        let incoming_profiles: Vec<AccountProfile> = match peek.magic.as_str() {
            ARCHIVE_MAGIC_V3_ENCRYPTED => {
                let encrypted: PortableEncryptedArchiveV3 =
                    serde_json::from_str(&raw).map_err(|e| {
                        ArchiveError::IoOrFormat(format!(
                            "Invalid encrypted backup archive {:?}: {}",
                            source, e
                        ))
                    })?;
                let decrypted_json = cipher::open_portable_payload(&encrypted, passphrase)?;
                let payload: PortableArchivePayload = serde_json::from_slice(&decrypted_json)
                    .map_err(|e| {
                        ArchiveError::IoOrFormat(format!(
                            "Decrypted backup payload is invalid JSON: {}",
                            e
                        ))
                    })?;
                payload.profiles
            }
            ARCHIVE_MAGIC_V2 => {
                let parsed: PortableArchiveV2 = serde_json::from_str(&raw).map_err(|e| {
                    ArchiveError::IoOrFormat(format!("Invalid backup archive {:?}: {}", source, e))
                })?;
                parsed.profiles
            }
            other => {
                return Err(ArchiveError::IoOrFormat(format!(
                    "Unsupported backup format '{}' (expected '{}' or '{}')",
                    other, ARCHIVE_MAGIC_V3_ENCRYPTED, ARCHIVE_MAGIC_V2
                )));
            }
        };

        let mut summary = ArchiveSummary {
            imported: 0,
            merged: 0,
            skipped: 0,
            warnings: Vec::new(),
        };

        // Validate and unseal any ciphertext envelopes up front BEFORE taking `.vault.lock` or
        // mutating disk state so foreign-machine `agsv3:` payloads fail fast and atomically.
        let mut ready_profiles = Vec::with_capacity(incoming_profiles.len());
        for mut incoming in incoming_profiles {
            incoming.email = incoming.email.trim().to_string();
            if !incoming.email.contains('@') || incoming.grants.is_empty() {
                summary.skipped += 1;
                continue;
            }
            unseal_imported_profile_grants(&mut incoming, &self.key_seed, self.is_fallback_seed)
                .map_err(ArchiveError::IoOrFormat)?;
            if incoming.grants.is_empty() {
                summary.skipped += 1;
                continue;
            }
            ready_profiles.push(incoming);
        }

        if ready_profiles.is_empty() {
            return Ok(summary);
        }

        let _guard = self
            .acquire_advisory_lock()
            .map_err(ArchiveError::IoOrFormat)?;
        let mut current = self
            .list_or_reconcile_under_lock()
            .map_err(ArchiveError::IoOrFormat)?;
        for mut incoming in ready_profiles {
            if let Some(existing_idx) = current
                .iter()
                .position(|p| p.email.trim().eq_ignore_ascii_case(incoming.email.trim()))
            {
                let mut merged = current[existing_idx].clone();
                merged.email = merged.email.trim().to_string();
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
                if merged.telemetry.is_none() {
                    merged.telemetry = incoming.telemetry;
                }
                merged.validation_blocked = false;
                merged.banned = false;
                merged.validation_url = None;
                merged.appeal_url = None;
                if let Some(ref mut q) = merged.quota {
                    q.is_forbidden = false;
                    q.forbidden_reason = None;
                }
                self.save_account_under_lock(&merged)
                    .map_err(ArchiveError::IoOrFormat)?;
                current[existing_idx] = merged;
                summary.merged += 1;
            } else {
                if ensure_safe_identifier(&incoming.id, "id").is_err()
                    || current.iter().any(|p| p.id == incoming.id)
                {
                    incoming.id = Uuid::new_v4().to_string();
                }
                if !incoming.grants.contains_key(&incoming.preferred_track) {
                    if let Some(&first_track) = incoming.grants.keys().next() {
                        incoming.preferred_track = first_track;
                    }
                }
                if incoming.telemetry.is_none() {
                    incoming.telemetry = Some(TelemetryIds::generate_random());
                }
                if !incoming.validation_blocked {
                    incoming.validation_url = None;
                }
                if !incoming.banned {
                    incoming.appeal_url = None;
                }
                if let Some(ref mut q) = incoming.quota {
                    if !q.is_forbidden {
                        q.forbidden_reason = None;
                    }
                }
                self.save_account_under_lock(&incoming)
                    .map_err(ArchiveError::IoOrFormat)?;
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
    primary_seed: &str,
    allow_legacy_static_fallback: bool,
) -> Result<(AccountProfile, bool), String> {
    if let Ok(mut v2_profile) = serde_json::from_str::<AccountProfile>(raw) {
        ensure_safe_identifier(&v2_profile.id, "account_id")?;
        if v2_profile.id != expected_id {
            return Err(format!(
                "Account record ID mismatch for '{}': embedded id is '{}'",
                expected_id, v2_profile.id
            ));
        }
        let had_legacy_v1_cipher = raw.contains("ags_enc_v2_");
        let migrated_seed =
            unseal_profile_grants(&mut v2_profile, primary_seed, allow_legacy_static_fallback)?;
        return Ok((v2_profile, had_legacy_v1_cipher || migrated_seed));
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
        let (rt, _) = cipher::open_secret_with_seed(
            &ch_val.refresh_token,
            &id,
            primary_seed,
            allow_legacy_static_fallback,
        )?;
        if rt.trim().is_empty() {
            continue;
        }
        let at = cipher::open_secret_with_seed(
            &ch_val.access_token,
            &id,
            primary_seed,
            allow_legacy_static_fallback,
        )
        .map(|(s, _)| s)
        .unwrap_or_default();
        let id_tok = ch_val
            .id_token
            .and_then(|s| {
                cipher::open_secret_with_seed(&s, &id, primary_seed, allow_legacy_static_fallback)
                    .ok()
                    .map(|(pt, _)| pt)
            })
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
    let (primary_rt, _) = cipher::open_secret_with_seed(
        &legacy.token.refresh_token,
        &id,
        primary_seed,
        allow_legacy_static_fallback,
    )?;
    if !primary_rt.trim().is_empty() {
        let primary_at = cipher::open_secret_with_seed(
            &legacy.token.access_token,
            &id,
            primary_seed,
            allow_legacy_static_fallback,
        )
        .map(|(s, _)| s)
        .unwrap_or_default();
        let primary_id_tok = legacy
            .token
            .id_token
            .and_then(|s| {
                cipher::open_secret_with_seed(&s, &id, primary_seed, allow_legacy_static_fallback)
                    .ok()
                    .map(|(pt, _)| pt)
            })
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
        tier_checked_at: None,
        tier_id_checked: false,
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
    let is_unblocked_healthy = |p: &AccountProfile| {
        !p.disabled
            && !p.banned
            && !p.validation_blocked
            && !p.quota.as_ref().is_some_and(|q| q.is_forbidden)
    };
    let either_healthy = is_unblocked_healthy(survivor) || is_unblocked_healthy(&incoming);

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
    match (survivor.tier_checked_at, incoming.tier_checked_at) {
        (Some(a), Some(b)) if b > a => {
            survivor.tier_checked_at = Some(b);
            survivor.tier_id_checked = incoming.tier_id_checked;
        }
        (Some(a), Some(b)) if a == b => {
            survivor.tier_id_checked |= incoming.tier_id_checked;
        }
        (Some(_), Some(_)) | (Some(_), None) => {}
        (None, Some(b)) => {
            survivor.tier_checked_at = Some(b);
            survivor.tier_id_checked = incoming.tier_id_checked;
        }
        (None, None) => {
            survivor.tier_id_checked |= incoming.tier_id_checked;
        }
    }
    if survivor.telemetry.is_none() {
        survivor.telemetry = incoming.telemetry;
    }

    let had_healthy_quota = survivor.quota.as_ref().is_some_and(|q| !q.is_forbidden)
        || incoming.quota.as_ref().is_some_and(|q| !q.is_forbidden);
    let survivor_tier = survivor
        .quota
        .as_ref()
        .and_then(|q| q.subscription_tier.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let survivor_tier_id = survivor
        .quota
        .as_ref()
        .and_then(|q| q.subscription_tier_id.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let incoming_tier = incoming
        .quota
        .as_ref()
        .and_then(|q| q.subscription_tier.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let incoming_tier_id = incoming
        .quota
        .as_ref()
        .and_then(|q| q.subscription_tier_id.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    match (&mut survivor.quota, incoming.quota) {
        (None, Some(q)) => survivor.quota = Some(q),
        (Some(cur), Some(mut inc_q)) => {
            if inc_q.last_updated > cur.last_updated {
                let inc_tier_empty = inc_q
                    .subscription_tier
                    .as_deref()
                    .map(str::trim)
                    .unwrap_or_default()
                    .is_empty();
                let inc_tier_id_empty = inc_q
                    .subscription_tier_id
                    .as_deref()
                    .map(str::trim)
                    .unwrap_or_default()
                    .is_empty();
                if inc_tier_empty && inc_tier_id_empty {
                    inc_q.subscription_tier = survivor_tier;
                    inc_q.subscription_tier_id = survivor_tier_id;
                } else if inc_tier_empty
                    && survivor_tier.is_some()
                    && inc_q
                        .subscription_tier_id
                        .as_deref()
                        .zip(survivor_tier_id.as_deref())
                        .is_some_and(|(a, b)| a.trim().eq_ignore_ascii_case(b))
                {
                    inc_q.subscription_tier = survivor_tier;
                } else if inc_tier_id_empty
                    && survivor_tier_id.is_some()
                    && inc_q
                        .subscription_tier
                        .as_deref()
                        .zip(survivor_tier.as_deref())
                        .is_some_and(|(a, b)| a.trim().eq_ignore_ascii_case(b))
                {
                    inc_q.subscription_tier_id = survivor_tier_id;
                }
                if inc_q.is_forbidden && inc_q.forbidden_reason.is_none() {
                    inc_q.forbidden_reason = cur.forbidden_reason.clone();
                }
                *cur = inc_q;
            } else {
                let cur_tier_empty = cur
                    .subscription_tier
                    .as_deref()
                    .map(str::trim)
                    .unwrap_or_default()
                    .is_empty();
                let cur_tier_id_empty = cur
                    .subscription_tier_id
                    .as_deref()
                    .map(str::trim)
                    .unwrap_or_default()
                    .is_empty();
                if cur_tier_empty && cur_tier_id_empty {
                    cur.subscription_tier = incoming_tier;
                    cur.subscription_tier_id = incoming_tier_id;
                } else if cur_tier_empty
                    && incoming_tier.is_some()
                    && cur
                        .subscription_tier_id
                        .as_deref()
                        .zip(incoming_tier_id.as_deref())
                        .is_some_and(|(a, b)| a.trim().eq_ignore_ascii_case(b))
                {
                    cur.subscription_tier = incoming_tier;
                } else if cur_tier_id_empty
                    && incoming_tier_id.is_some()
                    && cur
                        .subscription_tier
                        .as_deref()
                        .zip(incoming_tier.as_deref())
                        .is_some_and(|(a, b)| a.trim().eq_ignore_ascii_case(b))
                {
                    cur.subscription_tier_id = incoming_tier_id;
                }
                if cur.is_forbidden && cur.forbidden_reason.is_none() {
                    cur.forbidden_reason = inc_q.forbidden_reason;
                }
            }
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
    if let Some(ref mut q) = survivor.quota {
        if !survivor.disabled
            && !survivor.banned
            && !survivor.validation_blocked
            && (had_healthy_quota || either_healthy)
        {
            q.is_forbidden = false;
            q.forbidden_reason = None;
        } else if !q.is_forbidden {
            q.forbidden_reason = None;
        }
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

fn seal_profile_grants(profile: &mut AccountProfile, primary_seed: &str) -> Result<(), String> {
    let ctx = profile.id.clone();
    for grant in profile.grants.values_mut() {
        grant.access_token =
            cipher::seal_secret_with_seed(&grant.access_token, &ctx, primary_seed)?;
        grant.refresh_token =
            cipher::seal_secret_with_seed(&grant.refresh_token, &ctx, primary_seed)?;
        if let Some(ref id_tok) = grant.id_token {
            grant.id_token = Some(cipher::seal_secret_with_seed(id_tok, &ctx, primary_seed)?);
        }
    }
    Ok(())
}

fn unseal_profile_grants(
    profile: &mut AccountProfile,
    primary_seed: &str,
    allow_legacy_static_fallback: bool,
) -> Result<bool, String> {
    let ctx = profile.id.clone();
    let mut migrated_any = false;
    for grant in profile.grants.values_mut() {
        let (at, m_at) = cipher::open_secret_with_seed(
            &grant.access_token,
            &ctx,
            primary_seed,
            allow_legacy_static_fallback,
        )?;
        let (rt, m_rt) = cipher::open_secret_with_seed(
            &grant.refresh_token,
            &ctx,
            primary_seed,
            allow_legacy_static_fallback,
        )?;
        grant.access_token = at;
        grant.refresh_token = rt;
        migrated_any |= m_at || m_rt;
        if let Some(ref id_tok) = grant.id_token {
            let (id_pt, m_id) = cipher::open_secret_with_seed(
                id_tok,
                &ctx,
                primary_seed,
                allow_legacy_static_fallback,
            )?;
            grant.id_token = Some(id_pt);
            migrated_any |= m_id;
        }
    }
    Ok(migrated_any)
}

fn unseal_imported_profile_grants(
    profile: &mut AccountProfile,
    primary_seed: &str,
    allow_legacy_static_fallback: bool,
) -> Result<(), String> {
    let ctx = profile.id.clone();
    for (track, grant) in &mut profile.grants {
        if cipher::is_cipher_envelope(&grant.refresh_token) {
            let (rt, _) = cipher::open_secret_with_seed(
                &grant.refresh_token,
                &ctx,
                primary_seed,
                allow_legacy_static_fallback,
            )
            .map_err(|e| {
                format!(
                    "Cannot decrypt sealed {} refresh_token for '{}' (encrypted on another machine or corrupted): {}",
                    track.as_label(),
                    profile.email,
                    e
                )
            })?;
            grant.refresh_token = rt;
        }
        if cipher::is_cipher_envelope(&grant.access_token) {
            let (at, _) = cipher::open_secret_with_seed(
                &grant.access_token,
                &ctx,
                primary_seed,
                allow_legacy_static_fallback,
            )
            .map_err(|e| {
                format!(
                    "Cannot decrypt sealed {} access_token for '{}' (encrypted on another machine or corrupted): {}",
                    track.as_label(),
                    profile.email,
                    e
                )
            })?;
            grant.access_token = at;
        }
        if let Some(ref id_tok) = grant.id_token {
            if cipher::is_cipher_envelope(id_tok) {
                let (unsealed_id, _) = cipher::open_secret_with_seed(
                    id_tok,
                    &ctx,
                    primary_seed,
                    allow_legacy_static_fallback,
                )
                .map_err(|e| {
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

fn rename_staging_atomic(staging: &Path, path: &Path) -> Result<(), std::io::Error> {
    #[cfg(windows)]
    {
        const RETRY_DELAYS_MS: [u64; 5] = [10, 20, 30, 40, 50];
        let mut last_err = match fs::rename(staging, path) {
            Ok(()) => return Ok(()),
            Err(e) => e,
        };
        for delay_ms in RETRY_DELAYS_MS {
            let is_transient = last_err.kind() == std::io::ErrorKind::PermissionDenied
                || matches!(last_err.raw_os_error(), Some(5 | 32 | 33));
            if !is_transient {
                return Err(last_err);
            }
            std::thread::sleep(Duration::from_millis(delay_ms));
            match fs::rename(staging, path) {
                Ok(()) => return Ok(()),
                Err(e) => last_err = e,
            }
        }
        Err(last_err)
    }
    #[cfg(not(windows))]
    {
        fs::rename(staging, path)
    }
}

pub fn write_atomic_private(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let stem = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("record");
    let staging = path.with_file_name(format!(".{}.tmp.{}", stem, Uuid::new_v4().simple()));

    let mut open_opts = OpenOptions::new();
    open_opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        open_opts.mode(0o600);
    }
    let mut file = open_opts
        .open(&staging)
        .map_err(|e| format!("Failed creating staging file {:?}: {}", staging, e))?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Err(e) = file.set_permissions(fs::Permissions::from_mode(0o600)) {
            drop(file);
            let _ = fs::remove_file(&staging);
            return Err(format!(
                "Failed setting 0600 permissions on staging file {:?}: {}",
                staging, e
            ));
        }
    }

    if let Err(e) = file.write_all(bytes).and_then(|()| file.flush()) {
        drop(file);
        let _ = fs::remove_file(&staging);
        return Err(format!("Failed writing staging file {:?}: {}", staging, e));
    }
    drop(file);

    if let Err(rename_err) = rename_staging_atomic(&staging, path) {
        let _ = fs::remove_file(&staging);
        return Err(format!(
            "Failed atomically replacing {:?} from staging {:?}: {}",
            path, staging, rename_err
        ));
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
        let backup_pass = BackupPassphrase::new("StrongPortablePassphrase!2027".to_string());
        let exported = vault.export_archive(&backup_path, &backup_pass).unwrap();
        assert_eq!(exported.count, 2);
        assert!(exported.encrypted);

        // Exported v3 archive on disk MUST contain ZERO raw refresh/access tokens
        let exported_raw = fs::read_to_string(&backup_path).unwrap();
        assert!(exported_raw.contains(ARCHIVE_MAGIC_V3_ENCRYPTED));
        assert!(exported_raw.contains("agsv3p:"));
        assert!(!exported_raw.contains("1//0g_alice_valid_rt"));
        assert!(!exported_raw.contains("1//0g_bob_deleted_rt"));
        assert!(!exported_raw.contains("ya29.sample_access"));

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

        // 1. Legacy v2 archive containing a foreign-machine `agsv3:` ciphertext MUST fail with an explicit
        // error and NEVER overwrite Alice's valid account with undecryptable ciphertext!
        let foreign_ct = cipher::seal_with_custom_hw_for_test(
            "1//0g_foreign_machine_rt",
            &alice.id,
            "different-workstation-hardware-uid",
        );
        let bad_archive_path = dir.path().join("foreign-sealed-backup.json");
        let bad_archive = serde_json::json!({
            "magic": ARCHIVE_MAGIC_V2,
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

        let err = vault.import_archive(&bad_archive_path, None).unwrap_err();
        assert!(err
            .message()
            .contains("Cannot decrypt sealed unified refresh_token for 'alice@example.com'"));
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

        // 2. Valid encrypted v3 portable backup import succeeds under a single lock and clears Bob's tombstone!
        let summary = vault
            .import_archive(&backup_path, Some(&backup_pass))
            .unwrap();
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

    #[test]
    fn write_atomic_private_writes_cleanly_fails_atomically_and_cleans_staging() {
        let dir = TempDir::new().unwrap();
        let target = dir.path().join("secret.json");

        write_atomic_private(&target, b"payload-v1").unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"payload-v1");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&target).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }

        // Atomic overwrite succeeds and leaves zero staging files
        write_atomic_private(&target, b"payload-v2").unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"payload-v2");
        let leftovers: Vec<_> = fs::read_dir(dir.path())
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().contains(".tmp."))
            .collect();
        assert!(
            leftovers.is_empty(),
            "Unexpected staging leftovers: {:?}",
            leftovers
        );

        // When target path is a directory, rename fails cleanly WITHOUT non-atomic fallback and removes staging
        let blocking_dir = dir.path().join("cannot-replace-dir");
        fs::create_dir(&blocking_dir).unwrap();
        let err = write_atomic_private(&blocking_dir, b"should-fail").unwrap_err();
        assert!(err.contains("Failed atomically replacing"));
        assert!(blocking_dir.is_dir());
        let leftovers_after_err: Vec<_> = fs::read_dir(dir.path())
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().contains(".tmp."))
            .collect();
        assert!(
            leftovers_after_err.is_empty(),
            "Staging file must be cleaned up after failed rename: {:?}",
            leftovers_after_err
        );
    }

    #[test]
    fn list_accounts_does_not_rewrite_manifest_when_unreadable_orphan_exists() {
        let dir = TempDir::new().unwrap();
        let vault = Vault::open_at(dir.path().to_path_buf()).unwrap();

        let (acc, _) = vault
            .upsert_grant(
                Some("stable@example.com"),
                None,
                None,
                GrantTrack::Unified,
                sample_grant("1//0g_stable_rt"),
                None,
                false,
            )
            .unwrap()
            .unwrap();

        // Write valid single-line compact v2 manifest; `persist_manifest` always writes pretty multi-line JSON
        let compact_manifest = format!(
            r#"{{"schema_version":2,"version":2,"profile_ids":["{}"],"tombstone_digests":[]}}"#,
            acc.id
        );
        let manifest_path = dir.path().join("index.json");
        fs::write(&manifest_path, &compact_manifest).unwrap();

        // Place an unreadable orphan JSON file (not tracked in index.json)
        fs::write(
            dir.path().join("accounts").join("unreadable-orphan.json"),
            b"{not-valid-json",
        )
        .unwrap();

        let listed = vault.list_accounts().unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].id, acc.id);
        assert_eq!(
            fs::read_to_string(&manifest_path).unwrap(),
            compact_manifest,
            "Unreadable orphan file must NOT cause index.json to be rewritten on every list/ping poll"
        );

        // Counterpart: a manifest-tracked unreadable entry MUST still be pruned and rewrite index.json
        let broken_tracked = format!(
            r#"{{"schema_version":2,"version":2,"profile_ids":["{}","unreadable-orphan"],"tombstone_digests":[]}}"#,
            acc.id
        );
        fs::write(&manifest_path, &broken_tracked).unwrap();
        let after_prune = vault.list_accounts().unwrap();
        assert_eq!(after_prune.len(), 1);
        let rewritten = fs::read_to_string(&manifest_path).unwrap();
        assert!(!rewritten.contains("unreadable-orphan"));
    }

    #[test]
    fn merge_duplicate_profile_preserves_subscription_tier_and_clears_sticky_forbidden_state() {
        let make_profile = |id: &str, quota: Option<QuotaSnapshot>, banned: bool, blocked: bool| {
            let mut grants = BTreeMap::new();
            grants.insert(GrantTrack::Unified, sample_grant("1//0g_dup_rt"));
            AccountProfile {
                id: id.to_string(),
                email: "dup@example.com".to_string(),
                display_name: None,
                project_id: None,
                tier_checked_at: None,
                tier_id_checked: false,
                preferred_track: GrantTrack::Unified,
                grants,
                telemetry: None,
                quota,
                disabled: false,
                banned,
                validation_blocked: blocked,
                validation_url: blocked.then(|| "https://accounts.google.com/verify".to_string()),
                appeal_url: banned.then(|| "https://support.google.com/appeal".to_string()),
                created_at: 1_800_000_000,
                last_used: 1_850_000_000,
            }
        };

        // Case 1: newer incoming snapshot lacks subscription_tier -> preserves survivor's tier
        let mut s1 = make_profile(
            "s1",
            Some(QuotaSnapshot {
                groups: Vec::new(),
                models: Vec::new(),
                subscription_tier: Some("Google AI Ultra".to_string()),
                subscription_tier_id: None,
                last_updated: 200,
                is_forbidden: true,
                forbidden_reason: Some("old 403".to_string()),
            }),
            true,
            false,
        );
        let inc1 = make_profile(
            "inc1",
            Some(QuotaSnapshot {
                groups: Vec::new(),
                models: Vec::new(),
                subscription_tier: None,
                subscription_tier_id: None,
                last_updated: 250,
                is_forbidden: false,
                forbidden_reason: None,
            }),
            false,
            false,
        );
        merge_duplicate_profile(&mut s1, inc1);
        assert!(!s1.banned);
        assert_eq!(s1.appeal_url, None);
        let q1 = s1.quota.as_ref().unwrap();
        assert!(!q1.is_forbidden);
        assert_eq!(q1.forbidden_reason, None);
        assert_eq!(q1.subscription_tier.as_deref(), Some("Google AI Ultra"));

        // Case 2: survivor has newer forbidden quota, incoming has older healthy quota + tier -> clears sticky forbidden & adopts tier
        let mut s2 = make_profile(
            "s2",
            Some(QuotaSnapshot {
                groups: Vec::new(),
                models: Vec::new(),
                subscription_tier: None,
                subscription_tier_id: None,
                last_updated: 300,
                is_forbidden: true,
                forbidden_reason: Some("stale 403".to_string()),
            }),
            false,
            true,
        );
        let inc2 = make_profile(
            "inc2",
            Some(QuotaSnapshot {
                groups: Vec::new(),
                models: Vec::new(),
                subscription_tier: Some("Google AI Pro".to_string()),
                subscription_tier_id: None,
                last_updated: 100,
                is_forbidden: false,
                forbidden_reason: None,
            }),
            false,
            false,
        );
        merge_duplicate_profile(&mut s2, inc2);
        assert!(!s2.validation_blocked);
        assert_eq!(s2.validation_url, None);
        let q2 = s2.quota.as_ref().unwrap();
        assert!(!q2.is_forbidden);
        assert_eq!(q2.forbidden_reason, None);
        assert_eq!(q2.subscription_tier.as_deref(), Some("Google AI Pro"));

        // Case 3: both records forbidden -> remains forbidden
        let mut s3 = make_profile(
            "s3",
            Some(QuotaSnapshot {
                groups: Vec::new(),
                models: Vec::new(),
                subscription_tier: None,
                subscription_tier_id: None,
                last_updated: 300,
                is_forbidden: true,
                forbidden_reason: Some("403 forbidden".to_string()),
            }),
            false,
            false,
        );
        let inc3 = make_profile(
            "inc3",
            Some(QuotaSnapshot {
                groups: Vec::new(),
                models: Vec::new(),
                subscription_tier: None,
                subscription_tier_id: None,
                last_updated: 200,
                is_forbidden: true,
                forbidden_reason: Some("403 forbidden".to_string()),
            }),
            false,
            false,
        );
        merge_duplicate_profile(&mut s3, inc3);
        assert!(s3.quota.as_ref().unwrap().is_forbidden);

        // Case 4: blocked + forbidden quota merged with healthy fresh duplicate (`quota: None`)
        let mut s4 = make_profile(
            "s4",
            Some(QuotaSnapshot {
                groups: Vec::new(),
                models: Vec::new(),
                subscription_tier: Some("Google AI Pro".to_string()),
                subscription_tier_id: None,
                last_updated: 300,
                is_forbidden: true,
                forbidden_reason: Some("validation required".to_string()),
            }),
            false,
            true,
        );
        let inc4 = make_profile("inc4", None, false, false);
        merge_duplicate_profile(&mut s4, inc4);
        assert!(!s4.validation_blocked);
        assert_eq!(s4.validation_url, None);
        let q4 = s4.quota.as_ref().unwrap();
        assert!(!q4.is_forbidden);
        assert_eq!(q4.forbidden_reason, None);
        assert_eq!(q4.subscription_tier.as_deref(), Some("Google AI Pro"));

        // Case 5: healthy fresh survivor (`quota: None`) merged with banned + forbidden quota duplicate
        let mut s5 = make_profile("s5", None, false, false);
        let inc5 = make_profile(
            "inc5",
            Some(QuotaSnapshot {
                groups: Vec::new(),
                models: Vec::new(),
                subscription_tier: Some("Google AI Ultra".to_string()),
                subscription_tier_id: None,
                last_updated: 350,
                is_forbidden: true,
                forbidden_reason: Some("account suspended".to_string()),
            }),
            true,
            false,
        );
        merge_duplicate_profile(&mut s5, inc5);
        assert!(!s5.banned);
        assert_eq!(s5.appeal_url, None);
        let q5 = s5.quota.as_ref().unwrap();
        assert!(!q5.is_forbidden);
        assert_eq!(q5.forbidden_reason, None);
        assert_eq!(q5.subscription_tier.as_deref(), Some("Google AI Ultra"));

        // Case 6: matching tier name inherits missing subscription_tier_id (e.g. g1-plus-tier)
        let mut s6 = make_profile(
            "s6",
            Some(QuotaSnapshot {
                groups: Vec::new(),
                models: Vec::new(),
                subscription_tier: Some("Antigravity Starter Quota".to_string()),
                subscription_tier_id: Some("g1-plus-tier".to_string()),
                last_updated: 100,
                is_forbidden: false,
                forbidden_reason: None,
            }),
            false,
            false,
        );
        let inc6 = make_profile(
            "inc6",
            Some(QuotaSnapshot {
                groups: Vec::new(),
                models: Vec::new(),
                subscription_tier: Some("Antigravity Starter Quota".to_string()),
                subscription_tier_id: None,
                last_updated: 200,
                is_forbidden: false,
                forbidden_reason: None,
            }),
            false,
            false,
        );
        merge_duplicate_profile(&mut s6, inc6);
        let q6 = s6.quota.as_ref().unwrap();
        assert_eq!(q6.subscription_tier_id.as_deref(), Some("g1-plus-tier"));

        // Case 7: `else` arm (`cur.last_updated >= inc_q.last_updated`) matching name inherits tier_id,
        // while mismatched name refuses to inherit stale tier_id
        let mut s7 = make_profile(
            "s7",
            Some(QuotaSnapshot {
                groups: Vec::new(),
                models: Vec::new(),
                subscription_tier: Some("Antigravity Starter Quota".to_string()),
                subscription_tier_id: None,
                last_updated: 300,
                is_forbidden: false,
                forbidden_reason: None,
            }),
            false,
            false,
        );
        let inc7 = make_profile(
            "inc7",
            Some(QuotaSnapshot {
                groups: Vec::new(),
                models: Vec::new(),
                subscription_tier: Some("Antigravity Starter Quota".to_string()),
                subscription_tier_id: Some("g1-plus-tier".to_string()),
                last_updated: 200,
                is_forbidden: false,
                forbidden_reason: None,
            }),
            false,
            false,
        );
        merge_duplicate_profile(&mut s7, inc7);
        assert_eq!(
            s7.quota.as_ref().unwrap().subscription_tier_id.as_deref(),
            Some("g1-plus-tier")
        );

        // Case 8: mismatched tier names on BOTH `if` and `else` arms must NOT inherit older tier_id
        let mut s8_if = make_profile(
            "s8-if",
            Some(QuotaSnapshot {
                groups: Vec::new(),
                models: Vec::new(),
                subscription_tier: Some("Antigravity Starter Quota".to_string()),
                subscription_tier_id: Some("g1-plus-tier".to_string()),
                last_updated: 100,
                is_forbidden: false,
                forbidden_reason: None,
            }),
            false,
            false,
        );
        let inc8_if = make_profile(
            "inc8-if",
            Some(QuotaSnapshot {
                groups: Vec::new(),
                models: Vec::new(),
                subscription_tier: Some("Google AI Pro".to_string()),
                subscription_tier_id: None,
                last_updated: 200,
                is_forbidden: false,
                forbidden_reason: None,
            }),
            false,
            false,
        );
        merge_duplicate_profile(&mut s8_if, inc8_if);
        assert_eq!(
            s8_if.quota.as_ref().unwrap().subscription_tier.as_deref(),
            Some("Google AI Pro")
        );
        assert_eq!(s8_if.quota.as_ref().unwrap().subscription_tier_id, None);

        let mut s8_else = make_profile(
            "s8-else",
            Some(QuotaSnapshot {
                groups: Vec::new(),
                models: Vec::new(),
                subscription_tier: Some("Google AI Pro".to_string()),
                subscription_tier_id: None,
                last_updated: 300,
                is_forbidden: false,
                forbidden_reason: None,
            }),
            false,
            false,
        );
        let inc8_else = make_profile(
            "inc8-else",
            Some(QuotaSnapshot {
                groups: Vec::new(),
                models: Vec::new(),
                subscription_tier: Some("Antigravity Starter Quota".to_string()),
                subscription_tier_id: Some("g1-plus-tier".to_string()),
                last_updated: 200,
                is_forbidden: false,
                forbidden_reason: None,
            }),
            false,
            false,
        );
        merge_duplicate_profile(&mut s8_else, inc8_else);
        assert_eq!(
            s8_else.quota.as_ref().unwrap().subscription_tier.as_deref(),
            Some("Google AI Pro")
        );
        assert_eq!(s8_else.quota.as_ref().unwrap().subscription_tier_id, None);

        // Case 9: ID-only newer snapshot MUST NOT inherit mismatched older subscription_tier
        // (both `if` and `else` arms), while matching ID DOES inherit its display name
        let mut s9_if = make_profile(
            "s9-if",
            Some(QuotaSnapshot {
                groups: Vec::new(),
                models: Vec::new(),
                subscription_tier: Some("Google AI Ultra".to_string()),
                subscription_tier_id: Some("g1-ultra-tier".to_string()),
                last_updated: 100,
                is_forbidden: false,
                forbidden_reason: None,
            }),
            false,
            false,
        );
        let inc9_if = make_profile(
            "inc9-if",
            Some(QuotaSnapshot {
                groups: Vec::new(),
                models: Vec::new(),
                subscription_tier: None,
                subscription_tier_id: Some("free-tier".to_string()),
                last_updated: 200,
                is_forbidden: false,
                forbidden_reason: None,
            }),
            false,
            false,
        );
        merge_duplicate_profile(&mut s9_if, inc9_if);
        let q9_if = s9_if.quota.as_ref().unwrap();
        assert_eq!(q9_if.subscription_tier, None);
        assert_eq!(q9_if.subscription_tier_id.as_deref(), Some("free-tier"));

        let mut s9_else = make_profile(
            "s9-else",
            Some(QuotaSnapshot {
                groups: Vec::new(),
                models: Vec::new(),
                subscription_tier: None,
                subscription_tier_id: Some("free-tier".to_string()),
                last_updated: 300,
                is_forbidden: false,
                forbidden_reason: None,
            }),
            false,
            false,
        );
        let inc9_else = make_profile(
            "inc9-else",
            Some(QuotaSnapshot {
                groups: Vec::new(),
                models: Vec::new(),
                subscription_tier: Some("Google AI Ultra".to_string()),
                subscription_tier_id: Some("g1-ultra-tier".to_string()),
                last_updated: 200,
                is_forbidden: false,
                forbidden_reason: None,
            }),
            false,
            false,
        );
        merge_duplicate_profile(&mut s9_else, inc9_else);
        let q9_else = s9_else.quota.as_ref().unwrap();
        assert_eq!(q9_else.subscription_tier, None);
        assert_eq!(q9_else.subscription_tier_id.as_deref(), Some("free-tier"));

        let mut s9_match = make_profile(
            "s9-match",
            Some(QuotaSnapshot {
                groups: Vec::new(),
                models: Vec::new(),
                subscription_tier: Some("Antigravity Starter Quota".to_string()),
                subscription_tier_id: Some("g1-plus-tier".to_string()),
                last_updated: 100,
                is_forbidden: false,
                forbidden_reason: None,
            }),
            false,
            false,
        );
        let inc9_match = make_profile(
            "inc9-match",
            Some(QuotaSnapshot {
                groups: Vec::new(),
                models: Vec::new(),
                subscription_tier: None,
                subscription_tier_id: Some("g1-plus-tier".to_string()),
                last_updated: 200,
                is_forbidden: false,
                forbidden_reason: None,
            }),
            false,
            false,
        );
        merge_duplicate_profile(&mut s9_match, inc9_match);
        let q9_match = s9_match.quota.as_ref().unwrap();
        assert_eq!(
            q9_match.subscription_tier.as_deref(),
            Some("Antigravity Starter Quota")
        );
        assert_eq!(
            q9_match.subscription_tier_id.as_deref(),
            Some("g1-plus-tier")
        );
    }

    #[test]
    fn parse_v2_account_rejects_unsafe_or_mismatched_id() {
        let dir = TempDir::new().unwrap();
        let vault = Vault::open_at(dir.path().to_path_buf()).unwrap();

        let (acc, _) = vault
            .upsert_grant(
                Some("idcheck@example.com"),
                None,
                None,
                GrantTrack::Unified,
                sample_grant("1//0g_idcheck_rt"),
                None,
                false,
            )
            .unwrap()
            .unwrap();

        let valid_raw =
            fs::read_to_string(dir.path().join("accounts").join(format!("{}.json", acc.id)))
                .unwrap();

        // 1. Safe but mismatched embedded id vs filename
        let mismatched_path = dir.path().join("accounts").join("spoofed-filename.json");
        fs::write(&mismatched_path, &valid_raw).unwrap();
        let mismatch_err = vault.load_account("spoofed-filename").unwrap_err();
        assert!(mismatch_err.contains("ID mismatch"));

        // 2. Path-traversal embedded id inside a safe filename
        let traversal_raw = valid_raw.replace(&acc.id, "../escape");
        let traversal_path = dir.path().join("accounts").join("safe-name.json");
        fs::write(&traversal_path, &traversal_raw).unwrap();
        let traversal_err = vault.load_account("safe-name").unwrap_err();
        assert!(traversal_err.contains("Invalid account_id"));
    }

    #[test]
    fn email_trimming_and_import_normalization_across_reconcile_upsert_and_import() {
        let dir = TempDir::new().unwrap();
        let vault = Vault::open_at(dir.path().to_path_buf()).unwrap();

        // 1. Create a profile with whitespace-padded email directly on disk + another trimmed duplicate
        let mut grants_a = BTreeMap::new();
        grants_a.insert(GrantTrack::Standard, sample_grant("1//0g_trim_std"));
        let padded = AccountProfile {
            id: "trim-a".to_string(),
            email: "  TrimUser@Example.com  ".to_string(),
            display_name: None,
            project_id: None,
            tier_checked_at: None,
            tier_id_checked: false,
            preferred_track: GrantTrack::Standard,
            grants: grants_a,
            telemetry: None,
            quota: None,
            disabled: false,
            banned: false,
            validation_blocked: false,
            validation_url: None,
            appeal_url: None,
            created_at: 1_800_000_000,
            last_used: 1_800_000_000,
        };
        vault.save_account(&padded).unwrap();

        // `upsert_grant` with clean email must match the whitespace-padded stored profile
        let (merged_upsert, created) = vault
            .upsert_grant(
                Some("trimuser@example.com"),
                None,
                None,
                GrantTrack::Unified,
                sample_grant("1//0g_trim_uni"),
                None,
                false,
            )
            .unwrap()
            .unwrap();
        assert!(!created);
        assert_eq!(merged_upsert.id, "trim-a");
        assert_eq!(merged_upsert.email, "TrimUser@Example.com");

        // 2. Import archive with:
        // (a) existing account with whitespace email + telemetry to adopt onto a telemetry-less account
        // (b) brand-new account with whitespace email, mismatched preferred_track, missing telemetry, and stale URLs/forbidden_reason
        let mut existing_no_tel = vault.load_account("trim-a").unwrap();
        existing_no_tel.telemetry = None;
        vault.save_account(&existing_no_tel).unwrap();

        let archive_path = dir.path().join("norm-archive.json");
        let archive = serde_json::json!({
            "magic": ARCHIVE_MAGIC_V2,
            "exported_at": 1_900_000_000,
            "profiles": [
                {
                    "id": "import-existing",
                    "email": "  trimuser@example.com \n",
                    "preferred_track": "unified",
                    "grants": {
                        "unified": {
                            "access_token": "ya29.imp_uni",
                            "refresh_token": "1//0g_trim_uni_v2",
                            "expires_in": 3600,
                            "expires_at": 1_950_000_000,
                            "token_type": "Bearer"
                        }
                    },
                    "telemetry": {
                        "machine_id": "m-adopted",
                        "mac_machine_id": "mac-adopted",
                        "dev_device_id": "dev-adopted",
                        "sqm_id": "{SQM-ADOPTED}"
                    },
                    "created_at": 1_800_000_000,
                    "last_used": 1_900_000_000
                },
                {
                    "id": "import-new-dirty",
                    "email": "  fresh@example.com  ",
                    "preferred_track": "unified",
                    "grants": {
                        "standard": {
                            "access_token": "ya29.fresh_std",
                            "refresh_token": "1//0g_fresh_std_only",
                            "expires_in": 3600,
                            "expires_at": 1_950_000_000,
                            "token_type": "Bearer"
                        }
                    },
                    "telemetry": null,
                    "quota": {
                        "groups": [],
                        "models": [],
                        "last_updated": 1_900_000_000,
                        "is_forbidden": false,
                        "forbidden_reason": "stale error text"
                    },
                    "disabled": false,
                    "banned": false,
                    "validation_blocked": false,
                    "validation_url": "https://accounts.google.com/stale-verify",
                    "appeal_url": "https://support.google.com/stale-appeal",
                    "created_at": 1_800_000_000,
                    "last_used": 1_900_000_000
                }
            ]
        });
        fs::write(&archive_path, serde_json::to_vec_pretty(&archive).unwrap()).unwrap();

        let summary = vault.import_archive(&archive_path, None).unwrap();
        assert_eq!(summary.merged, 1);
        assert_eq!(summary.imported, 1);

        let updated_existing = vault.load_account("trim-a").unwrap();
        assert_eq!(
            updated_existing
                .telemetry
                .as_ref()
                .map(|t| t.machine_id.as_str()),
            Some("m-adopted"),
            "Merge import must adopt incoming telemetry when existing telemetry is None"
        );

        let imported_new = vault
            .list_accounts()
            .unwrap()
            .into_iter()
            .find(|p| p.email == "fresh@example.com")
            .expect("trimmed imported account present");
        assert_eq!(imported_new.preferred_track, GrantTrack::Standard);
        assert!(imported_new.telemetry.is_some());
        assert_eq!(imported_new.validation_url, None);
        assert_eq!(imported_new.appeal_url, None);
        assert_eq!(
            imported_new
                .quota
                .as_ref()
                .and_then(|q| q.forbidden_reason.as_deref()),
            None
        );
    }

    #[test]
    fn advisory_lock_drop_never_unlinks_replacement_owners_lock() {
        let dir = TempDir::new().unwrap();
        let vault = Vault::open_at(dir.path().to_path_buf()).unwrap();
        let lock_path = dir.path().join(ADVISORY_LOCK_FILENAME);

        let guard_a = vault.acquire_advisory_lock().unwrap();
        let token_a = fs::read_to_string(&lock_path).unwrap();
        assert_eq!(token_a, guard_a.owner_token);

        // Simulate Guard A stalling past stale_age so Guard B legitimately takes over
        std::thread::sleep(Duration::from_millis(25));
        let guard_b = vault
            .acquire_advisory_lock_with_budget(
                Duration::from_millis(100),
                Duration::from_millis(10),
            )
            .unwrap();
        let token_b = fs::read_to_string(&lock_path).unwrap();
        assert_ne!(token_a, token_b);
        assert_eq!(token_b, guard_b.owner_token);

        // Dropping stale Guard A MUST NOT unlink Guard B's live lock file!
        drop(guard_a);
        assert!(lock_path.is_file());
        assert_eq!(fs::read_to_string(&lock_path).unwrap(), token_b);

        // Dropping Guard B unlinks its own lock cleanly
        drop(guard_b);
        assert!(!lock_path.is_file());
    }

    #[test]
    fn corrupt_manifest_preserves_one_time_backup_and_mutating_save_retains_existing_disk_profiles()
    {
        let dir = TempDir::new().unwrap();
        let vault = Vault::open_at(dir.path().to_path_buf()).unwrap();

        let (acc_a, _) = vault
            .upsert_grant(
                Some("a@example.com"),
                None,
                None,
                GrantTrack::Standard,
                sample_grant("1//0g_a_rt"),
                None,
                false,
            )
            .unwrap()
            .unwrap();
        let (acc_b, _) = vault
            .upsert_grant(
                Some("b@example.com"),
                None,
                None,
                GrantTrack::Standard,
                sample_grant("1//0g_b_rt"),
                None,
                false,
            )
            .unwrap()
            .unwrap();

        let manifest_path = dir.path().join("index.json");
        let corrupt_backup_path = dir.path().join("index.json.corrupt");
        fs::write(&manifest_path, b"{corrupt-v1").unwrap();

        // Directly mutate via `save_account` (without calling `list_accounts` first)
        let mut grants_c = BTreeMap::new();
        grants_c.insert(GrantTrack::Unified, sample_grant("1//0g_c_rt"));
        let acc_c = AccountProfile {
            id: "acc-c".to_string(),
            email: "c@example.com".to_string(),
            display_name: None,
            project_id: None,
            tier_checked_at: None,
            tier_id_checked: false,
            preferred_track: GrantTrack::Unified,
            grants: grants_c,
            telemetry: None,
            quota: None,
            disabled: false,
            banned: false,
            validation_blocked: false,
            validation_url: None,
            appeal_url: None,
            created_at: 1_900_000_000,
            last_used: 1_900_000_000,
        };
        vault.save_account(&acc_c).unwrap();

        // 1. One-time corrupt backup preserved exact original bytes
        assert_eq!(fs::read(&corrupt_backup_path).unwrap(), b"{corrupt-v1");

        // 2. Recovered manifest retained existing disk profiles A & B alongside new profile C
        let manifest = vault.load_manifest().unwrap();
        assert!(manifest.profile_ids.contains(&acc_a.id));
        assert!(manifest.profile_ids.contains(&acc_b.id));
        assert!(manifest.profile_ids.contains(&acc_c.id));

        // 3. A second corruption event MUST NOT overwrite the original `index.json.corrupt`
        fs::write(&manifest_path, b"{corrupt-v2").unwrap();
        let _ = vault.list_accounts().unwrap();
        assert_eq!(fs::read(&corrupt_backup_path).unwrap(), b"{corrupt-v1");
    }

    #[test]
    fn encrypted_v3_backup_is_portable_across_machines_rejects_bad_passphrase_and_tampered_aad() {
        let dir_a = TempDir::new().unwrap();
        let dir_b = TempDir::new().unwrap();

        let vault_a = Vault::open_at_with_machine_uid(
            dir_a.path().to_path_buf(),
            Some("machine-seed-A".into()),
        )
        .unwrap();
        let vault_b = Vault::open_at_with_machine_uid(
            dir_b.path().to_path_buf(),
            Some("machine-seed-B".into()),
        )
        .unwrap();

        // Seed Machine A with secret OAuth grants
        let (acc_a, _) = vault_a
            .upsert_grant(
                Some("portable.alice@example.com"),
                Some("Alice Portable".into()),
                Some("proj-a".into()),
                GrantTrack::Unified,
                OAuthGrant {
                    access_token: "ya29.a0PORTABLE_ACCESS_SECRET_999".into(),
                    refresh_token: "1//0gPORTABLE_REFRESH_SECRET_999".into(),
                    expires_in: 3600,
                    expires_at: 1_950_000_000,
                    token_type: "Bearer".into(),
                    id_token: Some("eyJhbGciOiJSUzI1NiJ9.payload.sig".into()),
                },
                None,
                false,
            )
            .unwrap()
            .unwrap();

        // Seed Machine B with an existing untouched account
        let (existing_b, _) = vault_b
            .upsert_grant(
                Some("existing.bob@example.com"),
                Some("Bob Existing".into()),
                None,
                GrantTrack::Standard,
                sample_grant("1//0gEXISTING_BOB_SECRET"),
                None,
                false,
            )
            .unwrap()
            .unwrap();

        let backup_path = dir_a.path().join("cross-machine-v3.json");

        // 1. Weak passphrase (< 8 chars) rejected cleanly with ZERO files written
        let weak_pass = BackupPassphrase::new("short7!".to_string());
        assert!(matches!(
            vault_a.export_archive(&backup_path, &weak_pass),
            Err(ArchiveError::WeakPassphrase(_))
        ));
        assert!(!backup_path.exists());

        // 2. Export on Machine A with strong passphrase (including intentional spaces)
        let strong_pass = BackupPassphrase::new("  Cross Machine Pass! 2027  ".to_string());
        let report = vault_a.export_archive(&backup_path, &strong_pass).unwrap();
        assert_eq!(report.count, 1);
        assert!(report.encrypted);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&backup_path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }

        // Exported file must contain ZERO plaintext tokens or email
        let raw_backup = fs::read_to_string(&backup_path).unwrap();
        for forbidden in [
            "1//0gPORTABLE_REFRESH_SECRET_999",
            "ya29.a0PORTABLE_ACCESS_SECRET_999",
            "1//",
            "ya29.",
            "eyJhbGci",
            "portable.alice@example.com",
        ] {
            assert!(
                !raw_backup.contains(forbidden),
                "Encrypted backup leaked '{}' on disk!",
                forbidden
            );
        }

        // 3. Import on Machine B without passphrase -> PassphraseRequired, Vault B untouched
        assert!(matches!(
            vault_b.import_archive(&backup_path, None),
            Err(ArchiveError::PassphraseRequired(_))
        ));
        assert_eq!(vault_b.list_accounts().unwrap().len(), 1);

        // 4. Import on Machine B with trimmed/wrong passphrase -> InvalidPassphrase, Vault B untouched
        let trimmed_wrong = BackupPassphrase::new("Cross Machine Pass! 2027".to_string());
        assert!(matches!(
            vault_b.import_archive(&backup_path, Some(&trimmed_wrong)),
            Err(ArchiveError::InvalidPassphrase(_))
        ));
        assert_eq!(vault_b.list_accounts().unwrap().len(), 1);
        assert_eq!(
            vault_b
                .load_account(&existing_b.id)
                .unwrap()
                .grant(GrantTrack::Standard)
                .unwrap()
                .refresh_token,
            "1//0gEXISTING_BOB_SECRET"
        );

        // 5. Tamper with KDF metadata (`m_cost`) on disk -> InvalidPassphrase (AAD/KDF auth fails)
        let mut tampered_doc: serde_json::Value = serde_json::from_str(&raw_backup).unwrap();
        tampered_doc["m_cost"] = serde_json::json!(65_535);
        let tampered_path = dir_b.path().join("tampered-v3.json");
        fs::write(
            &tampered_path,
            serde_json::to_vec_pretty(&tampered_doc).unwrap(),
        )
        .unwrap();
        assert!(matches!(
            vault_b.import_archive(&tampered_path, Some(&strong_pass)),
            Err(ArchiveError::InvalidPassphrase(_))
        ));
        assert_eq!(vault_b.list_accounts().unwrap().len(), 1);

        // 6. Import on Machine B with exact passphrase -> succeeds & re-seals to Machine B's local `agsv3:`!
        let summary = vault_b
            .import_archive(&backup_path, Some(&strong_pass))
            .unwrap();
        assert_eq!(summary.imported, 1);
        assert_eq!(summary.merged, 0);
        assert_eq!(summary.skipped, 0);

        let restored = vault_b.load_account(&acc_a.id).unwrap();
        assert_eq!(restored.email, "portable.alice@example.com");
        assert_eq!(
            restored.grant(GrantTrack::Unified).unwrap().refresh_token,
            "1//0gPORTABLE_REFRESH_SECRET_999"
        );
        assert_eq!(
            restored.grant(GrantTrack::Unified).unwrap().access_token,
            "ya29.a0PORTABLE_ACCESS_SECRET_999"
        );
        assert_eq!(
            restored
                .grant(GrantTrack::Unified)
                .unwrap()
                .id_token
                .as_deref(),
            Some("eyJhbGciOiJSUzI1NiJ9.payload.sig")
        );

        // Machine B's account file on disk is sealed with Machine B's seed (cannot be opened by Machine A!)
        let machine_b_disk = fs::read_to_string(
            dir_b
                .path()
                .join("accounts")
                .join(format!("{}.json", acc_a.id)),
        )
        .unwrap();
        assert!(machine_b_disk.contains("agsv3:"));
        assert!(!machine_b_disk.contains("1//0gPORTABLE_REFRESH_SECRET_999"));
        let disk_profile: AccountProfile = serde_json::from_str(&machine_b_disk).unwrap();
        let sealed_rt = &disk_profile.grants[&GrantTrack::Unified].refresh_token;
        assert!(
            cipher::open_secret_with_seed(sealed_rt, &acc_a.id, "machine-seed-A", false).is_err(),
            "Re-sealed Machine B account must be bound to Machine B's key, not Machine A's"
        );
    }

    #[test]
    fn headless_container_empty_machine_uid_generates_unique_per_vault_seed_and_migrates_legacy_static(
    ) {
        let dir_1 = TempDir::new().unwrap();
        let dir_2 = TempDir::new().unwrap();

        // Pre-seed dir_1 with an account encrypted under legacy `"ag-local-workstation-seed"`
        fs::create_dir_all(dir_1.path().join("accounts")).unwrap();
        let legacy_rt = cipher::seal_secret_with_seed(
            "1//0gLEGACY_CONTAINER_RT",
            "legacy-container-acc",
            cipher::LEGACY_STATIC_WORKSTATION_SEED,
        )
        .unwrap();
        let legacy_at = cipher::seal_secret_with_seed(
            "ya29.legacy_container_at",
            "legacy-container-acc",
            cipher::LEGACY_STATIC_WORKSTATION_SEED,
        )
        .unwrap();
        let legacy_profile = serde_json::json!({
            "id": "legacy-container-acc",
            "email": "container@example.com",
            "preferred_track": "unified",
            "grants": {
                "unified": {
                    "access_token": legacy_at,
                    "refresh_token": legacy_rt,
                    "expires_in": 3600,
                    "expires_at": 1_950_000_000,
                    "token_type": "Bearer"
                }
            },
            "created_at": 1_800_000_000,
            "last_used": 1_800_000_000
        });
        fs::write(
            dir_1
                .path()
                .join("accounts")
                .join("legacy-container-acc.json"),
            serde_json::to_vec_pretty(&legacy_profile).unwrap(),
        )
        .unwrap();
        fs::write(
            dir_1.path().join("index.json"),
            serde_json::to_vec_pretty(&serde_json::json!({
                "schema_version": 2,
                "version": 2,
                "profile_ids": ["legacy-container-acc"],
                "tombstone_digests": []
            }))
            .unwrap(),
        )
        .unwrap();

        // Open both vaults simulating unavailable / whitespace-only machine_uid
        let vault_1 = Vault::open_at_with_machine_uid(dir_1.path().to_path_buf(), None).unwrap();
        let vault_2 =
            Vault::open_at_with_machine_uid(dir_2.path().to_path_buf(), Some("   \n".into()))
                .unwrap();
        assert!(vault_2.list_accounts().unwrap().is_empty());

        // Each vault created its own distinct 64-hex `.machine-seed` (`0600` on Unix)
        let seed_file_1 = dir_1.path().join(MACHINE_SEED_FILENAME);
        let seed_file_2 = dir_2.path().join(MACHINE_SEED_FILENAME);
        assert!(seed_file_1.is_file());
        assert!(seed_file_2.is_file());
        let seed_1 = fs::read_to_string(&seed_file_1).unwrap();
        let seed_2 = fs::read_to_string(&seed_file_2).unwrap();
        assert_eq!(seed_1.len(), 64);
        assert_eq!(seed_2.len(), 64);
        assert_ne!(
            seed_1, seed_2,
            "Independent container vaults must never share a seed"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&seed_file_1).unwrap().permissions().mode() & 0o777,
                0o600
            );
            assert_eq!(
                fs::metadata(&seed_file_2).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }

        // Vault Debug formatting MUST redact key_seed
        let vault_dbg = format!("{:?}", vault_1);
        assert!(!vault_dbg.contains(&seed_1));
        assert!(vault_dbg.contains("[REDACTED]"));

        // Seamless read + automatic migration on `list_accounts()`
        let migrated_accounts = vault_1.list_accounts().unwrap();
        assert_eq!(migrated_accounts.len(), 1);
        assert_eq!(
            migrated_accounts[0]
                .grant(GrantTrack::Unified)
                .unwrap()
                .refresh_token,
            "1//0gLEGACY_CONTAINER_RT"
        );

        // Disk record is now re-sealed with `seed_1` (NO LONGER decryptable by static seed or `seed_2`)
        let re_sealed_raw = fs::read_to_string(
            dir_1
                .path()
                .join("accounts")
                .join("legacy-container-acc.json"),
        )
        .unwrap();
        let disk_prof: AccountProfile = serde_json::from_str(&re_sealed_raw).unwrap();
        let new_ct = &disk_prof.grants[&GrantTrack::Unified].refresh_token;
        assert_ne!(new_ct, &legacy_rt);
        assert!(cipher::open_secret_with_seed(
            new_ct,
            "legacy-container-acc",
            cipher::LEGACY_STATIC_WORKSTATION_SEED,
            false
        )
        .is_err());
        assert!(
            cipher::open_secret_with_seed(new_ct, "legacy-container-acc", &seed_2, true).is_err()
        );
        assert_eq!(
            cipher::open_secret_with_seed(new_ct, "legacy-container-acc", &seed_1, false)
                .unwrap()
                .0,
            "1//0gLEGACY_CONTAINER_RT"
        );

        // Re-opening vault_1 reuses the persisted `.machine-seed` stably
        let vault_1_reopened =
            Vault::open_at_with_machine_uid(dir_1.path().to_path_buf(), None).unwrap();
        assert_eq!(
            vault_1_reopened
                .load_account("legacy-container-acc")
                .unwrap()
                .grant(GrantTrack::Unified)
                .unwrap()
                .refresh_token,
            "1//0gLEGACY_CONTAINER_RT"
        );
    }

    #[test]
    fn corrupt_or_unreadable_machine_seed_fails_closed_without_overwriting() {
        // 1. Short/corrupted existing `.machine-seed` MUST fail closed and remain untouched on disk
        let dir_short = TempDir::new().unwrap();
        let seed_short = dir_short.path().join(MACHINE_SEED_FILENAME);
        fs::write(&seed_short, b"truncated-seed").unwrap();
        let err_short = Vault::open_at_with_machine_uid(dir_short.path().to_path_buf(), None)
            .expect_err("Corrupt short .machine-seed must fail closed");
        assert!(err_short.contains("Refusing to overwrite corrupted or invalid vault machine seed"));
        assert_eq!(
            fs::read(&seed_short).unwrap(),
            b"truncated-seed",
            "Corrupt .machine-seed must NEVER be overwritten with a new random key"
        );

        // 2. Empty existing `.machine-seed` MUST fail closed and remain untouched
        let dir_empty = TempDir::new().unwrap();
        let seed_empty = dir_empty.path().join(MACHINE_SEED_FILENAME);
        fs::write(&seed_empty, b"").unwrap();
        let err_empty = Vault::open_at_with_machine_uid(dir_empty.path().to_path_buf(), None)
            .expect_err("Empty .machine-seed must fail closed");
        assert!(err_empty.contains("Refusing to overwrite corrupted or invalid vault machine seed"));
        assert_eq!(fs::read(&seed_empty).unwrap(), b"");

        // 3. Non-UTF-8 binary / I/O error (`InvalidData`) on existing `.machine-seed` MUST fail closed without overwriting
        let dir_bin = TempDir::new().unwrap();
        let seed_bin = dir_bin.path().join(MACHINE_SEED_FILENAME);
        let invalid_utf8: &[u8] = &[0xff, 0xfe, 0x00, 0x80, 0xaa];
        fs::write(&seed_bin, invalid_utf8).unwrap();
        let err_bin = Vault::open_at_with_machine_uid(dir_bin.path().to_path_buf(), None)
            .expect_err("Unreadable non-UTF-8 .machine-seed must fail closed");
        assert!(err_bin.contains("Refusing to overwrite unreadable vault machine seed"));
        assert_eq!(fs::read(&seed_bin).unwrap(), invalid_utf8);

        // 4. Directory occupying `.machine-seed` path fails closed as unreadable (non-NotFound)
        let dir_is_dir = TempDir::new().unwrap();
        let seed_dir = dir_is_dir.path().join(MACHINE_SEED_FILENAME);
        fs::create_dir(&seed_dir).unwrap();
        let err_dir = Vault::open_at_with_machine_uid(dir_is_dir.path().to_path_buf(), None)
            .expect_err("Directory at .machine-seed must fail closed");
        assert!(err_dir.contains("Refusing to overwrite unreadable vault machine seed"));
        assert!(seed_dir.is_dir());
    }
}

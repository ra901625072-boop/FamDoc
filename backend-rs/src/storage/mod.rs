//! StorageManager — multi-account Google Drive pooling, Cloudflare R2 S3v4,
//! local failover vault, recursive folder mapping, cascading reads,
//! atomic background sync leasing, crash recovery, and disconnect migration.

pub mod google_drive;
pub mod local;
pub mod r2;

use crate::config::AppConfig;
use crate::crypto::FernetCipher;
use crate::db::models::{FamilyRow, FileRow, FolderRow, StorageAccountRow};
use crate::db::repo::{
    get_family_by_id, get_folder_for_family, get_storage_account, list_storage_accounts,
    parse_account_folder_ids,
};
use crate::db::DbPool;
use crate::error::AppError;
use chrono::{Duration, Utc};
use google_drive::GoogleDriveClient;
use local::LocalVault;
use parking_lot::Mutex;
use r2::{R2Client, R2Credentials};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

const QUOTA_CACHE_TTL_SECONDS: i64 = 300;
const STALE_LEASE_MINUTES: i64 = 10;

#[derive(Clone)]
pub struct StorageManager {
    pub local: LocalVault,
    pub google: GoogleDriveClient,
    pub r2: R2Client,
    config: std::sync::Arc<AppConfig>,
    fernet: FernetCipher,
    availability_cache: std::sync::Arc<Mutex<HashMap<String, (bool, Instant)>>>,
}

impl StorageManager {
    pub fn new(
        config: std::sync::Arc<AppConfig>,
        http: reqwest::Client,
        fernet: FernetCipher,
    ) -> Self {
        let local = LocalVault::new(&config.local_vault_dir);
        let google = GoogleDriveClient::new(http.clone());
        let r2 = R2Client::new(http);
        Self {
            local,
            google,
            r2,
            config,
            fernet,
            availability_cache: std::sync::Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub fn with_google_client(mut self, google: GoogleDriveClient) -> Self {
        self.google = google;
        self
    }

    pub fn r2_credentials(&self, override_cfg: Option<&Value>) -> Option<R2Credentials> {
        R2Credentials::from_config(&self.config, override_cfg)
    }

    pub fn decrypt_family_config(&self, family: &FamilyRow) -> Value {
        family
            .storage_config_raw
            .as_deref()
            .map(|raw| self.fernet.decrypt_config(raw))
            .unwrap_or_else(|| json!({}))
    }

    pub fn decrypt_account_config(&self, acct: &StorageAccountRow) -> Value {
        let mut cfg = acct
            .config_raw
            .as_deref()
            .map(|raw| self.fernet.decrypt_config(raw))
            .unwrap_or_else(|| json!({}));
        if let Some(obj) = cfg.as_object_mut() {
            if let Some(ref vf) = acct.vault_folder_id {
                obj.insert("vault_folder_id".to_string(), json!(vf));
            }
            obj.insert("family_id".to_string(), json!(acct.family_id));
            obj.insert("storage_account_id".to_string(), json!(acct.id));
            if let Some(ref em) = acct.email {
                obj.insert("email".to_string(), json!(em));
            }
        }
        cfg
    }

    pub async fn initialize_family_storage(
        &self,
        db: &DbPool,
        family: &mut FamilyRow,
    ) -> Result<(), AppError> {
        if family.storage_provider.is_some() && family.vault_folder_id.is_some() {
            return Ok(());
        }

        // Fall back to local failover vault (matching Python behavior when no service-account.json)
        let vault_dir = self.local.ensure_family_dir(&family.id).await?;
        let vault_str = vault_dir.to_string_lossy().to_string();
        let enc_cfg = self
            .fernet
            .encrypt_config(&json!({ "vault_folder_id": vault_str }));

        match db {
            DbPool::Sqlite(p) => {
                sqlx::query(
                    "UPDATE families SET storage_provider = 'local', vault_folder_id = ?, storage_config = ? WHERE id = ?",
                )
                .bind(&vault_str)
                .bind(&enc_cfg)
                .bind(&family.id)
                .execute(p)
                .await?;
            }
            DbPool::Postgres(p) => {
                sqlx::query(
                    "UPDATE families SET storage_provider = 'local', vault_folder_id = $1, storage_config = $2 WHERE id = $3",
                )
                .bind(&vault_str)
                .bind(&enc_cfg)
                .bind(&family.id)
                .execute(p)
                .await?;
            }
        }

        family.storage_provider = Some("local".to_string());
        family.vault_folder_id = Some(vault_str);
        family.storage_config_raw = Some(enc_cfg);
        Ok(())
    }

    /// Return cascading read provider order starting from the file's primary provider:
    /// `google -> r2 -> local -> ...` (wrapped around).
    pub fn cascade_order(provider: &str) -> Vec<&'static str> {
        const ORDER: [&str; 3] = ["google", "r2", "local"];
        let Some(idx) = ORDER.iter().position(|&p| p == provider) else {
            return vec!["local"];
        };
        let mut out = Vec::with_capacity(3);
        for i in 0..3 {
            out.push(ORDER[(idx + i) % 3]);
        }
        out
    }

    /// Compute or refresh cached free space for a Google StorageAccount (300s TTL).
    /// Returns `None` for unlimited Workspace accounts or unknown quota limits.
    pub async fn get_or_refresh_free_space(
        &self,
        db: &DbPool,
        acct: &mut StorageAccountRow,
    ) -> Option<i64> {
        let now = Utc::now();
        if let Some(checked) = acct.quota_checked_at {
            if (now - checked).num_seconds() < QUOTA_CACHE_TTL_SECONDS {
                return acct
                    .cached_quota_total
                    .map(|total| (total - acct.cached_quota_used.unwrap_or(0)).max(0));
            }
        }

        let mut cfg = self.decrypt_account_config(acct);
        let has_creds = has_valid_google_creds(&cfg);
        if !has_creds {
            return acct
                .cached_quota_total
                .map(|total| (total - acct.cached_quota_used.unwrap_or(0)).max(0));
        }

        match self
            .google
            .get_quota(&mut cfg, Some(db), &self.fernet)
            .await
        {
            Ok((total, used)) => {
                acct.cached_quota_total = total;
                acct.cached_quota_used = Some(used);
                acct.quota_checked_at = Some(now);
                let _ = update_account_quota(db, acct.id, total, used, now).await;
                total.map(|t| (t - used).max(0))
            }
            Err(e) => {
                tracing::warn!("Failed to refresh free space for account {}: {e}", acct.id);
                acct.cached_quota_total
                    .map(|total| (total - acct.cached_quota_used.unwrap_or(0)).max(0))
            }
        }
    }

    /// Select best active StorageAccount for a file upload:
    /// **Most free space wins** (unlimited accounts treated as `i64::MAX`), tie-breaker = lower `priority`.
    pub async fn select_target_account(
        &self,
        db: &DbPool,
        family: &FamilyRow,
        file_size: i64,
    ) -> Option<StorageAccountRow> {
        let all_active = list_storage_accounts(db, &family.id, true)
            .await
            .unwrap_or_default();

        let valid: Vec<StorageAccountRow> = all_active
            .iter()
            .filter(|a| has_valid_google_creds(&self.decrypt_account_config(a)))
            .cloned()
            .collect();

        let mut candidates_src = if !valid.is_empty() { valid } else { all_active };

        if candidates_src.is_empty() {
            return None;
        }

        let mut ranked: Vec<(i128, i64, StorageAccountRow)> = Vec::new();
        for acct in &mut candidates_src {
            match self.get_or_refresh_free_space(db, acct).await {
                None => ranked.push((i128::MAX, acct.priority, acct.clone())),
                Some(free) if free >= file_size => {
                    ranked.push((free as i128, acct.priority, acct.clone()));
                }
                Some(_) => {}
            }
        }

        ranked.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
        ranked.into_iter().next().map(|(_, _, a)| a)
    }

    /// Resolve Google Drive account credentials for reading/modifying an existing file:
    /// 1. File's assigned `storage_account_id` (if `active` or `disconnecting`)
    /// 2. Any active Google account in the same family
    /// 3. Legacy single-account config on `families.storage_config`
    pub async fn resolve_file_account_config(&self, db: &DbPool, file: &FileRow) -> Option<Value> {
        if let Some(acct_id) = file.storage_account_id {
            if let Ok(Some(acct)) = get_storage_account(db, acct_id).await {
                if matches!(acct.status.as_str(), "active" | "disconnecting") {
                    let cfg = self.decrypt_account_config(&acct);
                    if has_valid_google_creds(&cfg) {
                        return Some(cfg);
                    }
                }
            }
        }

        if let Ok(accts) = list_storage_accounts(db, &file.family_id, true).await {
            for acct in accts {
                if acct.provider == "google" {
                    let cfg = self.decrypt_account_config(&acct);
                    if has_valid_google_creds(&cfg) {
                        return Some(cfg);
                    }
                }
            }
        }

        if let Ok(Some(family)) = get_family_by_id(db, &file.family_id).await {
            let fam_cfg = self.decrypt_family_config(&family);
            let mut g = fam_cfg
                .get("google")
                .cloned()
                .unwrap_or_else(|| fam_cfg.clone());
            if has_valid_google_creds(&g) {
                if let Some(obj) = g.as_object_mut() {
                    if let Some(ref vf) = family.vault_folder_id {
                        obj.entry("vault_folder_id".to_string())
                            .or_insert_with(|| json!(vf));
                    }
                    obj.insert("family_id".to_string(), json!(family.id));
                }
                return Some(g);
            }
        }
        None
    }

    /// Recursively ensure folder hierarchy exists on a specific StorageAccount's Google Drive.
    pub fn ensure_folder_for_account<'a>(
        &'a self,
        db: &'a DbPool,
        folder_id: Option<i64>,
        acct: &'a StorageAccountRow,
        family: &'a FamilyRow,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<String, AppError>> + Send + 'a>>
    {
        Box::pin(async move {
            let fallback_root = acct
                .vault_folder_id
                .clone()
                .or_else(|| family.vault_folder_id.clone())
                .unwrap_or_else(|| "root".to_string());

            let Some(fid) = folder_id else {
                return Ok(fallback_root);
            };
            let Some(folder) = get_folder_for_family(db, fid, &family.id, true).await? else {
                return Ok(fallback_root);
            };

            self.ensure_folder_recursive(db, &folder, acct, family)
                .await
        })
    }

    fn ensure_folder_recursive<'a>(
        &'a self,
        db: &'a DbPool,
        folder: &'a FolderRow,
        acct: &'a StorageAccountRow,
        family: &'a FamilyRow,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<String, AppError>> + Send + 'a>>
    {
        Box::pin(async move {
            let acct_key = acct.id.to_string();
            let mut folder_map = parse_account_folder_ids(folder.account_folder_ids_raw.as_deref());

            if let Some(existing) = folder_map.get(&acct_key).filter(|s| !s.is_empty()) {
                return Ok(existing.clone());
            }

            // Backwards compat: priority-0 / matching vault inherits legacy google_drive_folder_id
            if let Some(ref gfid) = folder.google_drive_folder_id {
                if !gfid.is_empty()
                    && (acct.priority == 0
                        || (family.vault_folder_id.is_some()
                            && acct.vault_folder_id == family.vault_folder_id))
                {
                    folder_map.insert(acct_key, gfid.clone());
                    let _ = save_folder_account_map(db, folder.id, &folder_map, None, None).await;
                    return Ok(gfid.clone());
                }
            }

            let parent_cloud_id = if let Some(pid) = folder.parent_id {
                if let Some(parent) = get_folder_for_family(db, pid, &family.id, true).await? {
                    self.ensure_folder_recursive(db, &parent, acct, family)
                        .await?
                } else {
                    acct.vault_folder_id
                        .clone()
                        .or_else(|| family.vault_folder_id.clone())
                        .unwrap_or_else(|| "root".to_string())
                }
            } else {
                acct.vault_folder_id
                    .clone()
                    .or_else(|| family.vault_folder_id.clone())
                    .unwrap_or_else(|| "root".to_string())
            };

            let mut acct_cfg = self.decrypt_account_config(acct);
            let cloud_folder_id = self
                .google
                .find_or_create_folder(
                    &mut acct_cfg,
                    &parent_cloud_id,
                    &folder.name,
                    Some(db),
                    &self.fernet,
                )
                .await?;

            folder_map.insert(acct_key, cloud_folder_id.clone());
            let set_gd = folder
                .google_drive_folder_id
                .is_none()
                .then_some(cloud_folder_id.as_str());
            let set_legacy = (family.storage_provider.as_deref() == Some("google")
                && folder.cloud_folder_id.is_none())
            .then_some(cloud_folder_id.as_str());
            let _ = save_folder_account_map(db, folder.id, &folder_map, set_gd, set_legacy).await;
            Ok(cloud_folder_id)
        })
    }

    /// Cascading full-file read (`google -> r2 -> local`).
    pub async fn read_file_bytes(&self, db: &DbPool, file: &FileRow) -> Result<Vec<u8>, AppError> {
        let cascade = Self::cascade_order(&file.storage_provider);
        for p_name in cascade {
            match p_name {
                "local" => {
                    let fid = file.local_file_id.as_deref().or_else(|| {
                        (file.storage_provider == "local")
                            .then_some(file.legacy_file_id.as_deref())
                            .flatten()
                    });
                    if let Some(id) = fid {
                        if let Ok(bytes) = self.local.read_bytes(&file.family_id, id).await {
                            return Ok(bytes);
                        }
                    }
                }
                "r2" => {
                    let fid = file
                        .cloud_file_id
                        .as_deref()
                        .or(file.local_file_id.as_deref())
                        .or(file.legacy_file_id.as_deref());
                    if let (Some(id), Some(creds)) = (fid, self.r2_credentials(None)) {
                        if let Ok(bytes) = self.r2.get_object_bytes(&creds, id).await {
                            return Ok(bytes);
                        }
                    }
                }
                "google" => {
                    let fid = file.google_drive_file_id.as_deref().or_else(|| {
                        (file.storage_provider == "google")
                            .then_some(
                                file.cloud_file_id
                                    .as_deref()
                                    .or(file.legacy_file_id.as_deref()),
                            )
                            .flatten()
                    });
                    if let (Some(id), Some(mut cfg)) =
                        (fid, self.resolve_file_account_config(db, file).await)
                    {
                        if let Ok(bytes) = self
                            .google
                            .download_file(&mut cfg, id, Some(db), &self.fernet)
                            .await
                        {
                            return Ok(bytes);
                        }
                    }
                }
                _ => {}
            }
        }
        Err(AppError::service_unavailable(format!(
            "File '{}' is temporarily unavailable. It may still be syncing to cloud storage. Please try again shortly.",
            file.filename
        )))
    }

    pub async fn delete_cloud_file(&self, db: &DbPool, file: &FileRow) {
        let mut deleted_somewhere = false;
        if let Some(ref gfid) = file.google_drive_file_id {
            if let Some(mut cfg) = self.resolve_file_account_config(db, file).await {
                if self
                    .google
                    .delete_file(&mut cfg, gfid, Some(db), &self.fernet)
                    .await
                    .is_ok()
                {
                    deleted_somewhere = true;
                }
            }
        }
        if !deleted_somewhere {
            match file.storage_provider.as_str() {
                "r2" => {
                    if let (Some(id), Some(creds)) =
                        (file.effective_file_id(), self.r2_credentials(None))
                    {
                        let _ = self.r2.delete_object(&creds, id).await;
                    }
                }
                _ => {
                    if let Some(id) = file.local_file_id.as_deref().or(file.effective_file_id()) {
                        let _ = self.local.delete_file(&file.family_id, id).await;
                    }
                }
            }
        }
    }

    pub async fn check_google_available(&self, db: &DbPool, cfg: &mut Value) -> bool {
        let key = crate::crypto::sha256_hex(&cfg.to_string());
        let ttl = std::time::Duration::from_secs(self.config.health_check_cache_ttl);
        {
            let cache = self.availability_cache.lock();
            if let Some((ok, ts)) = cache.get(&key) {
                if ts.elapsed() < ttl {
                    return *ok;
                }
            }
        }
        let ok = self.google.health_check(cfg, Some(db), &self.fernet).await;
        self.availability_cache
            .lock()
            .insert(key, (ok, Instant::now()));
        ok
    }

    /// Startup recovery: clean up orphaned local copies of files already committed to cloud storage.
    pub async fn recover_interrupted_syncs(&self, db: &DbPool) {
        let rows: Vec<(i64, String, String)> = match db {
            DbPool::Sqlite(p) => sqlx::query_as(
                "SELECT id, family_id, local_file_id FROM files WHERE storage_provider != 'local' AND local_file_id IS NOT NULL",
            )
            .fetch_all(p)
            .await
            .unwrap_or_default(),
            DbPool::Postgres(p) => sqlx::query_as(
                "SELECT CAST(id AS BIGINT), family_id, local_file_id FROM files WHERE storage_provider != 'local' AND local_file_id IS NOT NULL",
            )
            .fetch_all(p)
            .await
            .unwrap_or_default(),
        };

        for (id, fam_id, local_id) in rows {
            let _ = self.local.delete_file(&fam_id, &local_id).await;
            match db {
                DbPool::Sqlite(p) => {
                    let _ = sqlx::query("UPDATE files SET local_file_id = NULL WHERE id = ?")
                        .bind(id)
                        .execute(p)
                        .await;
                }
                DbPool::Postgres(p) => {
                    let _ = sqlx::query("UPDATE files SET local_file_id = NULL WHERE id = $1")
                        .bind(id as i32)
                        .execute(p)
                        .await;
                }
            }
            tracing::info!("Sync recovery cleared local copy {local_id} for file {id}");
        }
    }

    /// Atomic background sync worker cycle with 10-minute stale lease recovery and `sync_retry_count < 5`.
    pub async fn sync_pending_files(&self, db: &DbPool, batch_size: i64) -> (usize, usize, usize) {
        let now = Utc::now();
        let timeout = now - Duration::minutes(STALE_LEASE_MINUTES);
        let holder = format!(
            "worker-rs-{}",
            &uuid::Uuid::new_v4().simple().to_string()[..8]
        );

        let pending: Vec<FileRow> = match db {
            DbPool::Sqlite(p) => sqlx::query(
                "SELECT f.*, NULL AS uploader_email FROM files f
                 WHERE f.pending_sync = 1 AND f.deleted_at IS NULL AND f.sync_retry_count < 5
                   AND (f.lock_acquired_at IS NULL OR f.lock_acquired_at < ?)
                 ORDER BY f.pending_sync_at ASC LIMIT ?",
            )
            .bind(timeout)
            .bind(batch_size)
            .fetch_all(p)
            .await
            .map(|rs| rs.iter().map(crate::db::repo::map_file_sq).collect())
            .unwrap_or_default(),
            DbPool::Postgres(p) => sqlx::query(
                "SELECT f.*, NULL AS uploader_email FROM files f
                 WHERE f.pending_sync = true AND f.deleted_at IS NULL AND f.sync_retry_count < 5
                   AND (f.lock_acquired_at IS NULL OR f.lock_acquired_at < $1)
                 ORDER BY f.pending_sync_at ASC LIMIT $2",
            )
            .bind(timeout)
            .bind(batch_size)
            .fetch_all(p)
            .await
            .map(|rs| rs.iter().map(crate::db::repo::map_file_pg).collect())
            .unwrap_or_default(),
        };

        let (mut synced, mut failed, mut skipped) = (0usize, 0usize, 0usize);

        for file in pending {
            // Atomic optimistic lease
            let leased = match db {
                DbPool::Sqlite(p) => sqlx::query(
                    "UPDATE files SET lock_acquired_at = ?, lock_holder = ?
                     WHERE id = ? AND pending_sync = 1 AND deleted_at IS NULL
                       AND (lock_acquired_at IS NULL OR lock_acquired_at < ?)",
                )
                .bind(now)
                .bind(&holder)
                .bind(file.id)
                .bind(timeout)
                .execute(p)
                .await
                .map(|r| r.rows_affected())
                .unwrap_or(0),
                DbPool::Postgres(p) => sqlx::query(
                    "UPDATE files SET lock_acquired_at = $1, lock_holder = $2
                     WHERE id = $3 AND pending_sync = true AND deleted_at IS NULL
                       AND (lock_acquired_at IS NULL OR lock_acquired_at < $4)",
                )
                .bind(now)
                .bind(&holder)
                .bind(file.id as i32)
                .bind(timeout)
                .execute(p)
                .await
                .map(|r| r.rows_affected())
                .unwrap_or(0),
            };
            if leased == 0 {
                skipped += 1;
                continue;
            }

            let Ok(Some(family)) = get_family_by_id(db, &file.family_id).await else {
                release_lease(db, file.id, false).await;
                skipped += 1;
                continue;
            };

            let Some(target_acct) = self
                .select_target_account(db, &family, file.size_bytes)
                .await
            else {
                release_lease(db, file.id, false).await;
                skipped += 1;
                continue;
            };

            let mut target_cfg = self.decrypt_account_config(&target_acct);
            if !self.check_google_available(db, &mut target_cfg).await {
                release_lease(db, file.id, false).await;
                skipped += 1;
                continue;
            }

            let Some(ref local_id) = file.local_file_id else {
                release_lease(db, file.id, true).await;
                failed += 1;
                continue;
            };

            let Ok(content) = self.local.read_bytes(&file.family_id, local_id).await else {
                release_lease(db, file.id, true).await;
                failed += 1;
                continue;
            };

            let Ok(parent_id) = self
                .ensure_folder_for_account(db, file.folder_id, &target_acct, &family)
                .await
            else {
                release_lease(db, file.id, true).await;
                failed += 1;
                continue;
            };

            match self
                .google
                .upload_file_bytes(
                    &mut target_cfg,
                    &parent_id,
                    &file.filename,
                    content,
                    &file.file_type,
                    Some(db),
                    &self.fernet,
                )
                .await
            {
                Ok(res) => {
                    let _ = mark_file_synced(
                        db,
                        file.id,
                        target_acct.id,
                        &res.cloud_file_id,
                        res.cloud_link.as_deref(),
                        file.size_bytes,
                    )
                    .await;
                    let _ = self.local.delete_file(&file.family_id, local_id).await;
                    synced += 1;
                }
                Err(e) => {
                    tracing::error!("Background sync upload failed for file {}: {e}", file.id);
                    release_lease(db, file.id, true).await;
                    failed += 1;
                }
            }
        }

        (synced, failed, skipped)
    }

    /// Migrate all files (active and soft-deleted) off a disconnecting storage account.
    pub async fn migrate_account_files(&self, db: &DbPool, account_id: i64) {
        let Ok(Some(acct)) = get_storage_account(db, account_id).await else {
            return;
        };

        let files: Vec<FileRow> = match db {
            DbPool::Sqlite(p) => sqlx::query(
                "SELECT f.*, NULL AS uploader_email FROM files f WHERE f.storage_account_id = ?",
            )
            .bind(account_id)
            .fetch_all(p)
            .await
            .map(|rs| rs.iter().map(crate::db::repo::map_file_sq).collect())
            .unwrap_or_default(),
            DbPool::Postgres(p) => sqlx::query(
                "SELECT f.*, NULL AS uploader_email FROM files f WHERE f.storage_account_id = $1",
            )
            .bind(account_id as i32)
            .fetch_all(p)
            .await
            .map(|rs| rs.iter().map(crate::db::repo::map_file_pg).collect())
            .unwrap_or_default(),
        };

        tracing::info!(
            "Account Disconnect Migration: {} files for account {account_id}",
            files.len()
        );

        for file in files {
            let Ok(content) = self.read_file_bytes(db, &file).await else {
                continue;
            };
            let old_cloud_id = file
                .google_drive_file_id
                .clone()
                .or_else(|| file.cloud_file_id.clone());
            let Ok(Some(family)) = get_family_by_id(db, &file.family_id).await else {
                continue;
            };

            let target = self
                .select_target_account(db, &family, file.size_bytes)
                .await;
            if let Some(target_acct) = target.filter(|a| a.id != account_id) {
                let mut tcfg = self.decrypt_account_config(&target_acct);
                if let Ok(parent_id) = self
                    .ensure_folder_for_account(db, file.folder_id, &target_acct, &family)
                    .await
                {
                    if let Ok(res) = self
                        .google
                        .upload_file_bytes(
                            &mut tcfg,
                            &parent_id,
                            &file.filename,
                            content,
                            &file.file_type,
                            Some(db),
                            &self.fernet,
                        )
                        .await
                    {
                        let _ = reassign_migrated_cloud(
                            db,
                            file.id,
                            account_id,
                            target_acct.id,
                            &res.cloud_file_id,
                            res.cloud_link.as_deref(),
                            file.size_bytes,
                        )
                        .await;
                        if let Some(old_id) = old_cloud_id {
                            let mut old_cfg = self.decrypt_account_config(&acct);
                            let _ = self
                                .google
                                .delete_file(&mut old_cfg, &old_id, Some(db), &self.fernet)
                                .await;
                        }
                    }
                }
            } else if let Ok(local_id) = self
                .local
                .write_bytes(&file.family_id, &file.filename, &content)
                .await
            {
                let _ =
                    reassign_migrated_local(db, file.id, account_id, &local_id, file.size_bytes)
                        .await;
                if let Some(old_id) = old_cloud_id {
                    let mut old_cfg = self.decrypt_account_config(&acct);
                    let _ = self
                        .google
                        .delete_file(&mut old_cfg, &old_id, Some(db), &self.fernet)
                        .await;
                }
            }
        }

        let remaining: i64 = match db {
            DbPool::Sqlite(p) => {
                sqlx::query_scalar("SELECT COUNT(*) FROM files WHERE storage_account_id = ?")
                    .bind(account_id)
                    .fetch_one(p)
                    .await
                    .unwrap_or(1)
            }
            DbPool::Postgres(p) => sqlx::query_scalar(
                "SELECT CAST(COUNT(*) AS BIGINT) FROM files WHERE storage_account_id = $1",
            )
            .bind(account_id as i32)
            .fetch_one(p)
            .await
            .unwrap_or(1),
        };

        if remaining == 0 {
            let now = Utc::now();
            match db {
                DbPool::Sqlite(p) => {
                    let _ = sqlx::query(
                        "UPDATE storage_accounts SET status = 'disconnected', disconnected_at = ? WHERE id = ?",
                    )
                    .bind(now)
                    .bind(account_id)
                    .execute(p)
                    .await;
                }
                DbPool::Postgres(p) => {
                    let _ = sqlx::query(
                        "UPDATE storage_accounts SET status = 'disconnected', disconnected_at = $1 WHERE id = $2",
                    )
                    .bind(now)
                    .bind(account_id as i32)
                    .execute(p)
                    .await;
                }
            }
            tracing::info!("Account {account_id} disconnected cleanly");
        }
    }
}

pub fn has_valid_google_creds(cfg: &Value) -> bool {
    let non_empty = |k: &str| {
        cfg.get(k)
            .and_then(|v| v.as_str())
            .is_some_and(|s| !s.is_empty())
    };
    non_empty("client_id") && (non_empty("refresh_token") || non_empty("access_token"))
}

pub fn unix_now_f64() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

async fn update_account_quota(
    db: &DbPool,
    account_id: i64,
    total: Option<i64>,
    used: i64,
    checked_at: chrono::DateTime<Utc>,
) -> Result<(), sqlx::Error> {
    match db {
        DbPool::Sqlite(p) => {
            sqlx::query(
                "UPDATE storage_accounts SET cached_quota_total = ?, cached_quota_used = ?, quota_checked_at = ? WHERE id = ?",
            )
            .bind(total)
            .bind(used)
            .bind(checked_at)
            .bind(account_id)
            .execute(p)
            .await?;
        }
        DbPool::Postgres(p) => {
            sqlx::query(
                "UPDATE storage_accounts SET cached_quota_total = $1, cached_quota_used = $2, quota_checked_at = $3 WHERE id = $4",
            )
            .bind(total)
            .bind(used)
            .bind(checked_at)
            .bind(account_id as i32)
            .execute(p)
            .await?;
        }
    }
    Ok(())
}

async fn save_folder_account_map(
    db: &DbPool,
    folder_id: i64,
    map: &HashMap<String, String>,
    set_google_id: Option<&str>,
    set_legacy_id: Option<&str>,
) -> Result<(), sqlx::Error> {
    let json_s = serde_json::to_string(map).unwrap_or_else(|_| "{}".to_string());
    match db {
        DbPool::Sqlite(p) => {
            sqlx::query(
                "UPDATE folders SET account_folder_ids = ?,
                 google_drive_folder_id = COALESCE(?, google_drive_folder_id),
                 cloud_folder_id = COALESCE(?, cloud_folder_id)
                 WHERE id = ?",
            )
            .bind(&json_s)
            .bind(set_google_id)
            .bind(set_legacy_id)
            .bind(folder_id)
            .execute(p)
            .await?;
        }
        DbPool::Postgres(p) => {
            sqlx::query(
                "UPDATE folders SET account_folder_ids = $1,
                 google_drive_folder_id = COALESCE($2, google_drive_folder_id),
                 cloud_folder_id = COALESCE($3, cloud_folder_id)
                 WHERE id = $4",
            )
            .bind(&json_s)
            .bind(set_google_id)
            .bind(set_legacy_id)
            .bind(folder_id as i32)
            .execute(p)
            .await?;
        }
    }
    Ok(())
}

async fn release_lease(db: &DbPool, file_id: i64, inc_retry: bool) {
    match db {
        DbPool::Sqlite(p) => {
            let sql = if inc_retry {
                "UPDATE files SET lock_acquired_at = NULL, lock_holder = NULL, sync_retry_count = sync_retry_count + 1 WHERE id = ?"
            } else {
                "UPDATE files SET lock_acquired_at = NULL, lock_holder = NULL WHERE id = ?"
            };
            let _ = sqlx::query(sql).bind(file_id).execute(p).await;
        }
        DbPool::Postgres(p) => {
            let sql = if inc_retry {
                "UPDATE files SET lock_acquired_at = NULL, lock_holder = NULL, sync_retry_count = sync_retry_count + 1 WHERE id = $1"
            } else {
                "UPDATE files SET lock_acquired_at = NULL, lock_holder = NULL WHERE id = $1"
            };
            let _ = sqlx::query(sql).bind(file_id as i32).execute(p).await;
        }
    }
}

async fn mark_file_synced(
    db: &DbPool,
    file_id: i64,
    acct_id: i64,
    cloud_id: &str,
    cloud_link: Option<&str>,
    size_bytes: i64,
) -> Result<(), sqlx::Error> {
    match db {
        DbPool::Sqlite(p) => {
            sqlx::query(
                "UPDATE files SET google_drive_file_id = ?, primary_storage = 'google', storage_account_id = ?,
                 cloud_file_id = ?, cloud_link = ?, storage_provider = 'google', pending_sync = 0,
                 pending_sync_at = NULL, synced_to = 'google', lock_acquired_at = NULL, lock_holder = NULL,
                 sync_retry_count = 0, local_file_id = NULL WHERE id = ?",
            )
            .bind(cloud_id)
            .bind(acct_id)
            .bind(cloud_id)
            .bind(cloud_link)
            .bind(file_id)
            .execute(p)
            .await?;
            sqlx::query(
                "UPDATE storage_accounts SET cached_quota_used = COALESCE(cached_quota_used, 0) + ? WHERE id = ?",
            )
            .bind(size_bytes)
            .bind(acct_id)
            .execute(p)
            .await?;
        }
        DbPool::Postgres(p) => {
            sqlx::query(
                "UPDATE files SET google_drive_file_id = $1, primary_storage = 'google', storage_account_id = $2,
                 cloud_file_id = $1, cloud_link = $3, storage_provider = 'google', pending_sync = false,
                 pending_sync_at = NULL, synced_to = 'google', lock_acquired_at = NULL, lock_holder = NULL,
                 sync_retry_count = 0, local_file_id = NULL WHERE id = $4",
            )
            .bind(cloud_id)
            .bind(acct_id as i32)
            .bind(cloud_link)
            .bind(file_id as i32)
            .execute(p)
            .await?;
            sqlx::query(
                "UPDATE storage_accounts SET cached_quota_used = COALESCE(cached_quota_used, 0) + $1 WHERE id = $2",
            )
            .bind(size_bytes)
            .bind(acct_id as i32)
            .execute(p)
            .await?;
        }
    }
    Ok(())
}

async fn reassign_migrated_cloud(
    db: &DbPool,
    file_id: i64,
    old_acct: i64,
    new_acct: i64,
    cloud_id: &str,
    cloud_link: Option<&str>,
    size_bytes: i64,
) -> Result<(), sqlx::Error> {
    match db {
        DbPool::Sqlite(p) => {
            sqlx::query(
                "UPDATE files SET storage_account_id = ?, google_drive_file_id = ?, cloud_file_id = ?, cloud_link = ? WHERE id = ?",
            )
            .bind(new_acct)
            .bind(cloud_id)
            .bind(cloud_id)
            .bind(cloud_link)
            .bind(file_id)
            .execute(p)
            .await?;
            sqlx::query(
                "UPDATE storage_accounts SET cached_quota_used = COALESCE(cached_quota_used, 0) + ? WHERE id = ?",
            )
            .bind(size_bytes)
            .bind(new_acct)
            .execute(p)
            .await?;
            sqlx::query(
                "UPDATE storage_accounts SET cached_quota_used = MAX(0, COALESCE(cached_quota_used, 0) - ?) WHERE id = ?",
            )
            .bind(size_bytes)
            .bind(old_acct)
            .execute(p)
            .await?;
        }
        DbPool::Postgres(p) => {
            sqlx::query(
                "UPDATE files SET storage_account_id = $1, google_drive_file_id = $2, cloud_file_id = $2, cloud_link = $3 WHERE id = $4",
            )
            .bind(new_acct as i32)
            .bind(cloud_id)
            .bind(cloud_link)
            .bind(file_id as i32)
            .execute(p)
            .await?;
            sqlx::query(
                "UPDATE storage_accounts SET cached_quota_used = COALESCE(cached_quota_used, 0) + $1 WHERE id = $2",
            )
            .bind(size_bytes)
            .bind(new_acct as i32)
            .execute(p)
            .await?;
            sqlx::query(
                "UPDATE storage_accounts SET cached_quota_used = GREATEST(0, COALESCE(cached_quota_used, 0) - $1) WHERE id = $2",
            )
            .bind(size_bytes)
            .bind(old_acct as i32)
            .execute(p)
            .await?;
        }
    }
    Ok(())
}

async fn reassign_migrated_local(
    db: &DbPool,
    file_id: i64,
    old_acct: i64,
    local_id: &str,
    size_bytes: i64,
) -> Result<(), sqlx::Error> {
    match db {
        DbPool::Sqlite(p) => {
            sqlx::query(
                "UPDATE files SET storage_provider = 'local', storage_account_id = NULL, local_file_id = ?,
                 google_drive_file_id = NULL, cloud_file_id = NULL, pending_sync = 1 WHERE id = ?",
            )
            .bind(local_id)
            .bind(file_id)
            .execute(p)
            .await?;
            sqlx::query(
                "UPDATE storage_accounts SET cached_quota_used = MAX(0, COALESCE(cached_quota_used, 0) - ?) WHERE id = ?",
            )
            .bind(size_bytes)
            .bind(old_acct)
            .execute(p)
            .await?;
        }
        DbPool::Postgres(p) => {
            sqlx::query(
                "UPDATE files SET storage_provider = 'local', storage_account_id = NULL, local_file_id = $1,
                 google_drive_file_id = NULL, cloud_file_id = NULL, pending_sync = true WHERE id = $2",
            )
            .bind(local_id)
            .bind(file_id as i32)
            .execute(p)
            .await?;
            sqlx::query(
                "UPDATE storage_accounts SET cached_quota_used = GREATEST(0, COALESCE(cached_quota_used, 0) - $1) WHERE id = $2",
            )
            .bind(size_bytes)
            .bind(old_acct as i32)
            .execute(p)
            .await?;
        }
    }
    Ok(())
}

use chrono::{DateTime, NaiveDateTime, Utc};
use serde::{Deserialize, Serialize};

/// Parse SQLite/PostgreSQL timestamp text into UTC `DateTime<Utc>`.
pub fn parse_db_timestamp(raw: &str) -> DateTime<Utc> {
    if let Ok(dt) = DateTime::parse_from_rfc3339(raw) {
        return dt.with_timezone(&Utc);
    }
    for fmt in [
        "%Y-%m-%d %H:%M:%S%.f%#z",
        "%Y-%m-%d %H:%M:%S%.f",
        "%Y-%m-%d %H:%M:%S",
        "%Y-%m-%dT%H:%M:%S%.f",
        "%Y-%m-%dT%H:%M:%S",
    ] {
        if let Ok(dt) = DateTime::parse_from_str(raw, fmt) {
            return dt.with_timezone(&Utc);
        }
        if let Ok(ndt) = NaiveDateTime::parse_from_str(raw, fmt) {
            return ndt.and_utc();
        }
    }
    Utc::now()
}

pub fn format_db_timestamp(dt: &DateTime<Utc>) -> String {
    dt.format("%Y-%m-%d %H:%M:%S%.6f+00:00").to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UserRow {
    pub id: i64,
    pub username: String,
    pub email: String,
    pub password_hash: Option<String>,
    pub role: String,
    pub google_id: Option<String>,
    pub created_at: DateTime<Utc>,
    pub current_token_jti: Option<String>,
    pub mobile_token_jti: Option<String>,
    pub family_id: Option<String>,
}

pub const MAX_FAMILIES_PER_USER: i64 = 3;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UserFamilySummary {
    pub family_id: String,
    pub name: String,
    pub role: String,
    pub admin_id: i64,
    pub max_members: i64,
    pub member_count: i64,
    pub joined_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UserResponse {
    pub id: i64,
    pub username: String,
    pub email: String,
    pub role: String,
    pub created_at: DateTime<Utc>,
    pub family_id: Option<String>,
    pub has_password: bool,
    pub has_google: bool,
    pub families: Vec<UserFamilySummary>,
    pub max_families: i64,
}

impl From<UserRow> for UserResponse {
    fn from(u: UserRow) -> Self {
        let has_password = u.password_hash.is_some();
        let has_google = u.google_id.is_some();
        Self {
            id: u.id,
            username: u.username,
            email: u.email,
            role: u.role,
            created_at: u.created_at,
            family_id: u.family_id,
            has_password,
            has_google,
            families: Vec::new(),
            max_families: MAX_FAMILIES_PER_USER,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FamilyRow {
    pub id: String,
    pub name: String,
    pub admin_id: i64,
    pub secret_code_hash: String,
    pub secret_code_sha256: Option<String>,
    pub max_members: i64,
    pub created_at: DateTime<Utc>,
    pub expires_at: Option<DateTime<Utc>>,
    pub storage_provider: Option<String>,
    pub storage_config_raw: Option<String>,
    pub vault_folder_id: Option<String>,
    pub storage_quota_bytes: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FolderRow {
    pub id: i64,
    pub name: String,
    pub parent_id: Option<i64>,
    pub family_id: String,
    pub created_at: DateTime<Utc>,
    pub deleted_at: Option<DateTime<Utc>>,
    pub deletion_batch_id: Option<String>,
    pub cloud_folder_id: Option<String>,
    pub google_drive_folder_id: Option<String>,
    pub account_folder_ids_raw: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileRow {
    pub id: i64,
    pub filename: String,
    pub file_type: String,
    pub size_bytes: i64,
    pub uploader_id: Option<i64>,
    pub uploader_email: Option<String>,
    pub folder_id: Option<i64>,
    pub family_id: String,
    pub upload_date: DateTime<Utc>,
    pub deleted_at: Option<DateTime<Utc>>,
    pub deletion_batch_id: Option<String>,
    pub storage_provider: String,
    pub legacy_file_id: Option<String>,
    pub local_file_id: Option<String>,
    pub cloud_file_id: Option<String>,
    pub google_drive_file_id: Option<String>,
    pub primary_storage: Option<String>,
    pub backup_status: Option<String>,
    pub cloud_link: Option<String>,
    pub pending_sync: bool,
    pub pending_sync_at: Option<DateTime<Utc>>,
    pub synced_to: Option<String>,
    pub lock_acquired_at: Option<DateTime<Utc>>,
    pub lock_holder: Option<String>,
    pub sync_retry_count: i64,
    pub storage_account_id: Option<i64>,
}

impl FileRow {
    pub fn effective_file_id(&self) -> Option<&str> {
        self.cloud_file_id
            .as_deref()
            .filter(|s| !s.is_empty())
            .or_else(|| self.local_file_id.as_deref().filter(|s| !s.is_empty()))
            .or_else(|| self.legacy_file_id.as_deref().filter(|s| !s.is_empty()))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StorageAccountRow {
    pub id: i64,
    pub family_id: String,
    pub provider: String,
    pub external_account_id: Option<String>,
    pub email: Option<String>,
    pub label: Option<String>,
    pub vault_folder_id: Option<String>,
    pub config_raw: Option<String>,
    pub status: String,
    pub priority: i64,
    pub cached_quota_total: Option<i64>,
    pub cached_quota_used: Option<i64>,
    pub quota_checked_at: Option<DateTime<Utc>>,
    pub user_id: Option<i64>,
    pub created_at: DateTime<Utc>,
    pub disconnected_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SharedLinkRow {
    pub id: String,
    pub file_id: i64,
    pub family_id: String,
    pub password_hash: Option<String>,
    pub expires_at: Option<DateTime<Utc>>,
    pub max_downloads: Option<i64>,
    pub download_count: i64,
    pub created_at: DateTime<Utc>,
    pub created_by: Option<i64>,
}

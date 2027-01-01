//! Dual-dialect (SQLite WAL + PostgreSQL) repository helpers for all 10 FamDoc tables.
//! Handles PG `INT4`/`BIGINT`/`TIMESTAMPTZ`/`BOOLEAN` vs SQLite `INT8`/`DATETIME`/`INTEGER` cleanly.

use crate::db::models::{
    parse_db_timestamp, FamilyRow, FileRow, FolderRow, SharedLinkRow, StorageAccountRow,
    UserFamilySummary, UserResponse, UserRow, MAX_FAMILIES_PER_USER,
};
use crate::db::DbPool;
use chrono::{DateTime, Utc};
use serde_json::Value;
use sqlx::postgres::PgRow;
use sqlx::sqlite::SqliteRow;
use sqlx::Row;

// ---------------------------------------------------------------------------
// Cross-dialect column readers
// ---------------------------------------------------------------------------

pub fn sq_opt_dt(row: &SqliteRow, col: &str) -> Option<DateTime<Utc>> {
    row.try_get::<Option<DateTime<Utc>>, _>(col)
        .ok()
        .flatten()
        .or_else(|| {
            row.try_get::<Option<String>, _>(col)
                .ok()
                .flatten()
                .filter(|s| !s.is_empty())
                .map(|s| parse_db_timestamp(&s))
        })
}

pub fn sq_dt(row: &SqliteRow, col: &str) -> DateTime<Utc> {
    sq_opt_dt(row, col).unwrap_or_else(Utc::now)
}

pub fn pg_i64(row: &PgRow, col: &str) -> i64 {
    row.try_get::<i64, _>(col)
        .or_else(|_| row.try_get::<i32, _>(col).map(|v| v as i64))
        .unwrap_or(0)
}

pub fn pg_opt_i64(row: &PgRow, col: &str) -> Option<i64> {
    match row.try_get::<Option<i64>, _>(col) {
        Ok(v) => v,
        Err(_) => row
            .try_get::<Option<i32>, _>(col)
            .ok()
            .flatten()
            .map(|v| v as i64),
    }
}

pub fn pg_opt_dt(row: &PgRow, col: &str) -> Option<DateTime<Utc>> {
    row.try_get::<Option<DateTime<Utc>>, _>(col).ok().flatten()
}

pub fn pg_dt(row: &PgRow, col: &str) -> DateTime<Utc> {
    pg_opt_dt(row, col).unwrap_or_else(Utc::now)
}

pub fn sq_bool(row: &SqliteRow, col: &str) -> bool {
    row.try_get::<bool, _>(col)
        .or_else(|_| row.try_get::<i64, _>(col).map(|v| v != 0))
        .unwrap_or(false)
}

pub fn map_user_sq(r: &SqliteRow) -> UserRow {
    UserRow {
        id: r.get("id"),
        username: r.get("username"),
        email: r.get("email"),
        password_hash: r.try_get("password_hash").ok().flatten(),
        role: r
            .try_get::<Option<String>, _>("role")
            .ok()
            .flatten()
            .unwrap_or_else(|| "member".to_string()),
        google_id: r.try_get("google_id").ok().flatten(),
        created_at: sq_dt(r, "created_at"),
        current_token_jti: r.try_get("current_token_jti").ok().flatten(),
        mobile_token_jti: r.try_get("mobile_token_jti").ok().flatten(),
        family_id: r.try_get("family_id").ok().flatten(),
    }
}

pub fn map_user_pg(r: &PgRow) -> UserRow {
    UserRow {
        id: pg_i64(r, "id"),
        username: r.get("username"),
        email: r.get("email"),
        password_hash: r.try_get("password_hash").ok().flatten(),
        role: r
            .try_get::<Option<String>, _>("role")
            .ok()
            .flatten()
            .unwrap_or_else(|| "member".to_string()),
        google_id: r.try_get("google_id").ok().flatten(),
        created_at: pg_dt(r, "created_at"),
        current_token_jti: r.try_get("current_token_jti").ok().flatten(),
        mobile_token_jti: r.try_get("mobile_token_jti").ok().flatten(),
        family_id: r.try_get("family_id").ok().flatten(),
    }
}

pub fn map_family_sq(r: &SqliteRow) -> FamilyRow {
    FamilyRow {
        id: r.get("id"),
        name: r.get("name"),
        admin_id: r.get("admin_id"),
        secret_code_hash: r.get("secret_code_hash"),
        secret_code_sha256: r.try_get("secret_code_sha256").ok().flatten(),
        max_members: r.get("max_members"),
        created_at: sq_dt(r, "created_at"),
        expires_at: sq_opt_dt(r, "expires_at"),
        storage_provider: r.try_get("storage_provider").ok().flatten(),
        storage_config_raw: r.try_get("storage_config").ok().flatten(),
        vault_folder_id: r.try_get("vault_folder_id").ok().flatten(),
        storage_quota_bytes: r.try_get("storage_quota_bytes").unwrap_or(524_288_000),
    }
}

pub fn map_family_pg(r: &PgRow) -> FamilyRow {
    FamilyRow {
        id: r.get("id"),
        name: r.get("name"),
        admin_id: pg_i64(r, "admin_id"),
        secret_code_hash: r.get("secret_code_hash"),
        secret_code_sha256: r.try_get("secret_code_sha256").ok().flatten(),
        max_members: pg_i64(r, "max_members"),
        created_at: pg_dt(r, "created_at"),
        expires_at: pg_opt_dt(r, "expires_at"),
        storage_provider: r.try_get("storage_provider").ok().flatten(),
        storage_config_raw: r.try_get("storage_config").ok().flatten(),
        vault_folder_id: r.try_get("vault_folder_id").ok().flatten(),
        storage_quota_bytes: pg_i64(r, "storage_quota_bytes"),
    }
}

pub fn map_folder_sq(r: &SqliteRow) -> FolderRow {
    FolderRow {
        id: r.get("id"),
        name: r.get("name"),
        parent_id: r.try_get("parent_id").ok().flatten(),
        family_id: r.get("family_id"),
        created_at: sq_dt(r, "created_at"),
        deleted_at: sq_opt_dt(r, "deleted_at"),
        deletion_batch_id: r.try_get("deletion_batch_id").ok().flatten(),
        cloud_folder_id: r.try_get("cloud_folder_id").ok().flatten(),
        google_drive_folder_id: r.try_get("google_drive_folder_id").ok().flatten(),
        account_folder_ids_raw: r.try_get("account_folder_ids").ok().flatten(),
    }
}

pub fn map_folder_pg(r: &PgRow) -> FolderRow {
    FolderRow {
        id: pg_i64(r, "id"),
        name: r.get("name"),
        parent_id: pg_opt_i64(r, "parent_id"),
        family_id: r.get("family_id"),
        created_at: pg_dt(r, "created_at"),
        deleted_at: pg_opt_dt(r, "deleted_at"),
        deletion_batch_id: r.try_get("deletion_batch_id").ok().flatten(),
        cloud_folder_id: r.try_get("cloud_folder_id").ok().flatten(),
        google_drive_folder_id: r.try_get("google_drive_folder_id").ok().flatten(),
        account_folder_ids_raw: r.try_get("account_folder_ids").ok().flatten(),
    }
}

pub fn map_file_sq(r: &SqliteRow) -> FileRow {
    FileRow {
        id: r.get("id"),
        filename: r.get("filename"),
        file_type: r.get("file_type"),
        size_bytes: r.get("size_bytes"),
        uploader_id: r.try_get("uploader_id").ok().flatten(),
        uploader_email: r.try_get("uploader_email").ok().flatten(),
        folder_id: r.try_get("folder_id").ok().flatten(),
        family_id: r.get("family_id"),
        upload_date: sq_dt(r, "upload_date"),
        deleted_at: sq_opt_dt(r, "deleted_at"),
        deletion_batch_id: r.try_get("deletion_batch_id").ok().flatten(),
        storage_provider: r
            .try_get::<Option<String>, _>("storage_provider")
            .ok()
            .flatten()
            .unwrap_or_else(|| "local".to_string()),
        legacy_file_id: r.try_get("file_id").ok().flatten(),
        local_file_id: r.try_get("local_file_id").ok().flatten(),
        cloud_file_id: r.try_get("cloud_file_id").ok().flatten(),
        google_drive_file_id: r.try_get("google_drive_file_id").ok().flatten(),
        primary_storage: r.try_get("primary_storage").ok().flatten(),
        backup_status: r.try_get("backup_status").ok().flatten(),
        cloud_link: r.try_get("cloud_link").ok().flatten(),
        pending_sync: sq_bool(r, "pending_sync"),
        pending_sync_at: sq_opt_dt(r, "pending_sync_at"),
        synced_to: r.try_get("synced_to").ok().flatten(),
        lock_acquired_at: sq_opt_dt(r, "lock_acquired_at"),
        lock_holder: r.try_get("lock_holder").ok().flatten(),
        sync_retry_count: r.try_get("sync_retry_count").unwrap_or(0),
        storage_account_id: r.try_get("storage_account_id").ok().flatten(),
    }
}

pub fn map_file_pg(r: &PgRow) -> FileRow {
    FileRow {
        id: pg_i64(r, "id"),
        filename: r.get("filename"),
        file_type: r.get("file_type"),
        size_bytes: pg_i64(r, "size_bytes"),
        uploader_id: pg_opt_i64(r, "uploader_id"),
        uploader_email: r.try_get("uploader_email").ok().flatten(),
        folder_id: pg_opt_i64(r, "folder_id"),
        family_id: r.get("family_id"),
        upload_date: pg_dt(r, "upload_date"),
        deleted_at: pg_opt_dt(r, "deleted_at"),
        deletion_batch_id: r.try_get("deletion_batch_id").ok().flatten(),
        storage_provider: r
            .try_get::<Option<String>, _>("storage_provider")
            .ok()
            .flatten()
            .unwrap_or_else(|| "local".to_string()),
        legacy_file_id: r.try_get("file_id").ok().flatten(),
        local_file_id: r.try_get("local_file_id").ok().flatten(),
        cloud_file_id: r.try_get("cloud_file_id").ok().flatten(),
        google_drive_file_id: r.try_get("google_drive_file_id").ok().flatten(),
        primary_storage: r.try_get("primary_storage").ok().flatten(),
        backup_status: r.try_get("backup_status").ok().flatten(),
        cloud_link: r.try_get("cloud_link").ok().flatten(),
        pending_sync: r.try_get::<bool, _>("pending_sync").unwrap_or(false),
        pending_sync_at: pg_opt_dt(r, "pending_sync_at"),
        synced_to: r.try_get("synced_to").ok().flatten(),
        lock_acquired_at: pg_opt_dt(r, "lock_acquired_at"),
        lock_holder: r.try_get("lock_holder").ok().flatten(),
        sync_retry_count: pg_i64(r, "sync_retry_count"),
        storage_account_id: pg_opt_i64(r, "storage_account_id"),
    }
}

pub fn map_account_sq(r: &SqliteRow) -> StorageAccountRow {
    StorageAccountRow {
        id: r.get("id"),
        family_id: r.get("family_id"),
        provider: r.get("provider"),
        external_account_id: r.try_get("external_account_id").ok().flatten(),
        email: r.try_get("email").ok().flatten(),
        label: r.try_get("label").ok().flatten(),
        vault_folder_id: r.try_get("vault_folder_id").ok().flatten(),
        config_raw: r.try_get("config").ok().flatten(),
        status: r.get("status"),
        priority: r.try_get("priority").unwrap_or(0),
        cached_quota_total: r.try_get("cached_quota_total").ok().flatten(),
        cached_quota_used: r.try_get("cached_quota_used").ok().flatten(),
        quota_checked_at: sq_opt_dt(r, "quota_checked_at"),
        user_id: r.try_get("user_id").ok().flatten(),
        created_at: sq_dt(r, "created_at"),
        disconnected_at: sq_opt_dt(r, "disconnected_at"),
    }
}

pub fn map_account_pg(r: &PgRow) -> StorageAccountRow {
    StorageAccountRow {
        id: pg_i64(r, "id"),
        family_id: r.get("family_id"),
        provider: r.get("provider"),
        external_account_id: r.try_get("external_account_id").ok().flatten(),
        email: r.try_get("email").ok().flatten(),
        label: r.try_get("label").ok().flatten(),
        vault_folder_id: r.try_get("vault_folder_id").ok().flatten(),
        config_raw: r.try_get("config").ok().flatten(),
        status: r.get("status"),
        priority: pg_i64(r, "priority"),
        cached_quota_total: pg_opt_i64(r, "cached_quota_total"),
        cached_quota_used: pg_opt_i64(r, "cached_quota_used"),
        quota_checked_at: pg_opt_dt(r, "quota_checked_at"),
        user_id: pg_opt_i64(r, "user_id"),
        created_at: pg_dt(r, "created_at"),
        disconnected_at: pg_opt_dt(r, "disconnected_at"),
    }
}

pub fn map_shared_link_sq(r: &SqliteRow) -> SharedLinkRow {
    SharedLinkRow {
        id: r.get("id"),
        file_id: r.get("file_id"),
        family_id: r.get("family_id"),
        password_hash: r.try_get("password_hash").ok().flatten(),
        expires_at: sq_opt_dt(r, "expires_at"),
        max_downloads: r.try_get("max_downloads").ok().flatten(),
        download_count: r.try_get("download_count").unwrap_or(0),
        created_at: sq_dt(r, "created_at"),
        created_by: r.try_get("created_by").ok().flatten(),
    }
}

pub fn map_shared_link_pg(r: &PgRow) -> SharedLinkRow {
    SharedLinkRow {
        id: r.get("id"),
        file_id: pg_i64(r, "file_id"),
        family_id: r.get("family_id"),
        password_hash: r.try_get("password_hash").ok().flatten(),
        expires_at: pg_opt_dt(r, "expires_at"),
        max_downloads: pg_opt_i64(r, "max_downloads"),
        download_count: pg_i64(r, "download_count"),
        created_at: pg_dt(r, "created_at"),
        created_by: pg_opt_i64(r, "created_by"),
    }
}

/// Core shared lookups used across middleware, routers, and storage manager.
pub async fn get_user_by_id(pool: &DbPool, user_id: i64) -> Result<Option<UserRow>, sqlx::Error> {
    match pool {
        DbPool::Sqlite(p) => {
            let row = sqlx::query(
                "SELECT u.*, (SELECT fm.family_id FROM family_members fm WHERE fm.user_id = u.id ORDER BY fm.id ASC LIMIT 1) AS family_id
                 FROM users u WHERE u.id = ?",
            )
            .bind(user_id)
            .fetch_optional(p)
            .await?;
            Ok(row.as_ref().map(map_user_sq))
        }
        DbPool::Postgres(p) => {
            let row = sqlx::query(
                "SELECT u.*, (SELECT fm.family_id FROM family_members fm WHERE fm.user_id = u.id ORDER BY fm.id ASC LIMIT 1) AS family_id
                 FROM users u WHERE u.id = $1",
            )
            .bind(user_id as i32)
            .fetch_optional(p)
            .await?;
            Ok(row.as_ref().map(map_user_pg))
        }
    }
}

pub async fn is_token_revoked(pool: &DbPool, jti: &str) -> Result<bool, sqlx::Error> {
    match pool {
        DbPool::Sqlite(p) => {
            let row = sqlx::query("SELECT 1 FROM revoked_tokens WHERE jti = ?")
                .bind(jti)
                .fetch_optional(p)
                .await?;
            Ok(row.is_some())
        }
        DbPool::Postgres(p) => {
            let row = sqlx::query("SELECT 1 FROM revoked_tokens WHERE jti = $1")
                .bind(jti)
                .fetch_optional(p)
                .await?;
            Ok(row.is_some())
        }
    }
}

pub async fn create_user_session(
    pool: &DbPool,
    session_id: &str,
    user_id: i64,
    client_type: &str,
    token_jti: &str,
    user_agent: Option<&str>,
    active_family_id: Option<&str>,
) -> Result<(), sqlx::Error> {
    let now = Utc::now();
    let ua_trimmed: Option<String> = user_agent
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.chars().take(255).collect());
    match pool {
        DbPool::Sqlite(p) => {
            sqlx::query(
                "INSERT INTO user_sessions (session_id, user_id, client_type, token_jti, user_agent, active_family_id, created_at, last_seen_at, revoked_at)
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, NULL)",
            )
            .bind(session_id)
            .bind(user_id)
            .bind(client_type)
            .bind(token_jti)
            .bind(ua_trimmed.as_deref())
            .bind(active_family_id)
            .bind(now)
            .bind(now)
            .execute(p)
            .await?;
        }
        DbPool::Postgres(p) => {
            sqlx::query(
                "INSERT INTO user_sessions (session_id, user_id, client_type, token_jti, user_agent, active_family_id, created_at, last_seen_at, revoked_at)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8, NULL)",
            )
            .bind(session_id)
            .bind(user_id as i32)
            .bind(client_type)
            .bind(token_jti)
            .bind(ua_trimmed.as_deref())
            .bind(active_family_id)
            .bind(now)
            .bind(now)
            .execute(p)
            .await?;
        }
    }
    Ok(())
}

/// Checks whether a server-side session exists, belongs to `user_id`, and has not been revoked.
/// Returns `Ok(Some(active_family_id))` when active, `Ok(None)` when missing/revoked.
/// Touches `last_seen_at` only if older than 5 minutes to avoid unnecessary writes.
pub async fn is_session_active(
    pool: &DbPool,
    session_id: &str,
    user_id: i64,
) -> Result<Option<Option<String>>, sqlx::Error> {
    let now = Utc::now();
    match pool {
        DbPool::Sqlite(p) => {
            let row = sqlx::query(
                "SELECT last_seen_at, revoked_at, active_family_id FROM user_sessions WHERE session_id = ? AND user_id = ?",
            )
            .bind(session_id)
            .bind(user_id)
            .fetch_optional(p)
            .await?;
            let Some(r) = row else {
                return Ok(None);
            };
            if sq_opt_dt(&r, "revoked_at").is_some() {
                return Ok(None);
            }
            let active_family_id: Option<String> =
                r.try_get("active_family_id").ok().flatten();
            let last_seen = sq_dt(&r, "last_seen_at");
            if (now - last_seen).num_seconds() >= 300 {
                let _ = sqlx::query("UPDATE user_sessions SET last_seen_at = ? WHERE session_id = ?")
                    .bind(now)
                    .bind(session_id)
                    .execute(p)
                    .await;
            }
            Ok(Some(active_family_id))
        }
        DbPool::Postgres(p) => {
            let row = sqlx::query(
                "SELECT last_seen_at, revoked_at, active_family_id FROM user_sessions WHERE session_id = $1 AND user_id = $2",
            )
            .bind(session_id)
            .bind(user_id as i32)
            .fetch_optional(p)
            .await?;
            let Some(r) = row else {
                return Ok(None);
            };
            if pg_opt_dt(&r, "revoked_at").is_some() {
                return Ok(None);
            }
            let active_family_id: Option<String> =
                r.try_get("active_family_id").ok().flatten();
            let last_seen = pg_dt(&r, "last_seen_at");
            if (now - last_seen).num_seconds() >= 300 {
                let _ = sqlx::query("UPDATE user_sessions SET last_seen_at = $1 WHERE session_id = $2")
                    .bind(now)
                    .bind(session_id)
                    .execute(p)
                    .await;
            }
            Ok(Some(active_family_id))
        }
    }
}

pub async fn set_session_active_family(
    pool: &DbPool,
    session_id: &str,
    user_id: i64,
    active_family_id: Option<&str>,
) -> Result<(), sqlx::Error> {
    match pool {
        DbPool::Sqlite(p) => {
            sqlx::query(
                "UPDATE user_sessions SET active_family_id = ? WHERE session_id = ? AND user_id = ? AND revoked_at IS NULL",
            )
            .bind(active_family_id)
            .bind(session_id)
            .bind(user_id)
            .execute(p)
            .await?;
        }
        DbPool::Postgres(p) => {
            sqlx::query(
                "UPDATE user_sessions SET active_family_id = $1 WHERE session_id = $2 AND user_id = $3 AND revoked_at IS NULL",
            )
            .bind(active_family_id)
            .bind(session_id)
            .bind(user_id as i32)
            .execute(p)
            .await?;
        }
    }
    Ok(())
}

pub async fn count_user_families(pool: &DbPool, user_id: i64) -> Result<i64, sqlx::Error> {
    match pool {
        DbPool::Sqlite(p) => {
            sqlx::query_scalar(
                "SELECT COUNT(DISTINCT family_id) FROM family_members WHERE user_id = ?",
            )
            .bind(user_id)
            .fetch_one(p)
            .await
        }
        DbPool::Postgres(p) => {
            sqlx::query_scalar(
                "SELECT CAST(COUNT(DISTINCT family_id) AS BIGINT) FROM family_members WHERE user_id = $1",
            )
            .bind(user_id as i32)
            .fetch_one(p)
            .await
        }
    }
}

pub async fn get_user_membership_role(
    pool: &DbPool,
    family_id: &str,
    user_id: i64,
) -> Result<Option<String>, sqlx::Error> {
    match pool {
        DbPool::Sqlite(p) => {
            sqlx::query_scalar(
                "SELECT role FROM family_members WHERE family_id = ? AND user_id = ?",
            )
            .bind(family_id)
            .bind(user_id)
            .fetch_optional(p)
            .await
        }
        DbPool::Postgres(p) => {
            sqlx::query_scalar(
                "SELECT role FROM family_members WHERE family_id = $1 AND user_id = $2",
            )
            .bind(family_id)
            .bind(user_id as i32)
            .fetch_optional(p)
            .await
        }
    }
}

pub async fn list_user_families(
    pool: &DbPool,
    user_id: i64,
) -> Result<Vec<UserFamilySummary>, sqlx::Error> {
    match pool {
        DbPool::Sqlite(p) => {
            let rows = sqlx::query(
                "SELECT fm.family_id, fm.role, fm.joined_at, f.name, f.admin_id, f.max_members,
                        (SELECT COUNT(*) FROM family_members fm2 WHERE fm2.family_id = fm.family_id) AS member_count
                 FROM family_members fm
                 JOIN families f ON f.id = fm.family_id
                 WHERE fm.user_id = ?
                 ORDER BY fm.id ASC",
            )
            .bind(user_id)
            .fetch_all(p)
            .await?;
            Ok(rows
                .into_iter()
                .map(|r| UserFamilySummary {
                    family_id: r.get("family_id"),
                    name: r.get("name"),
                    role: r.get("role"),
                    admin_id: r.get("admin_id"),
                    max_members: r.get("max_members"),
                    member_count: r.get("member_count"),
                    joined_at: sq_dt(&r, "joined_at"),
                })
                .collect())
        }
        DbPool::Postgres(p) => {
            let rows = sqlx::query(
                "SELECT fm.family_id, fm.role, fm.joined_at, f.name, f.admin_id, f.max_members,
                        (SELECT CAST(COUNT(*) AS BIGINT) FROM family_members fm2 WHERE fm2.family_id = fm.family_id) AS member_count
                 FROM family_members fm
                 JOIN families f ON f.id = fm.family_id
                 WHERE fm.user_id = $1
                 ORDER BY fm.id ASC",
            )
            .bind(user_id as i32)
            .fetch_all(p)
            .await?;
            Ok(rows
                .into_iter()
                .map(|r| UserFamilySummary {
                    family_id: r.get("family_id"),
                    name: r.get("name"),
                    role: r.get("role"),
                    admin_id: pg_i64(&r, "admin_id"),
                    max_members: pg_i64(&r, "max_members"),
                    member_count: pg_i64(&r, "member_count"),
                    joined_at: pg_dt(&r, "joined_at"),
                })
                .collect())
        }
    }
}

/// Resolves `user.family_id` and per-family `user.role` based on `preferred_family_id`
/// (falling back to earliest membership). Preserves global `user.role` only if user belongs to 0 families.
pub async fn resolve_active_family_and_role(
    pool: &DbPool,
    user: &mut UserRow,
    preferred_family_id: Option<&str>,
) -> Result<(), sqlx::Error> {
    if let Some(pref) = preferred_family_id.filter(|s| !s.is_empty()) {
        if let Some(role) = get_user_membership_role(pool, pref, user.id).await? {
            user.family_id = Some(pref.to_string());
            user.role = role;
            return Ok(());
        }
    }
    if let Some(first_fid) = user.family_id.clone() {
        if let Some(role) = get_user_membership_role(pool, &first_fid, user.id).await? {
            user.role = role;
            return Ok(());
        }
    }
    Ok(())
}

pub async fn build_user_response(
    pool: &DbPool,
    user: &UserRow,
) -> Result<UserResponse, sqlx::Error> {
    let families = list_user_families(pool, user.id).await?;
    let mut resp = UserResponse::from(user.clone());
    resp.families = families;
    resp.max_families = MAX_FAMILIES_PER_USER;
    Ok(resp)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InsertMemberOutcome {
    Inserted,
    AlreadyMember(String),
    FamilyFull,
    UserLimitReached,
}

/// Atomically checks both family capacity (`max_members`) and per-user limit (`MAX_FAMILIES_PER_USER = 3`)
/// inside a transaction before inserting into `family_members`.
pub async fn insert_family_member_with_limits(
    pool: &DbPool,
    family_id: &str,
    user_id: i64,
    role: &str,
    max_members: i64,
) -> Result<InsertMemberOutcome, sqlx::Error> {
    let now = Utc::now();
    match pool {
        DbPool::Sqlite(p) => {
            let mut tx = p.begin().await?;
            let existing_role: Option<String> = sqlx::query_scalar(
                "SELECT role FROM family_members WHERE family_id = ? AND user_id = ?",
            )
            .bind(family_id)
            .bind(user_id)
            .fetch_optional(&mut *tx)
            .await?;
            if let Some(r) = existing_role {
                tx.commit().await?;
                return Ok(InsertMemberOutcome::AlreadyMember(r));
            }
            let fam_count: i64 =
                sqlx::query_scalar("SELECT COUNT(*) FROM family_members WHERE family_id = ?")
                    .bind(family_id)
                    .fetch_one(&mut *tx)
                    .await?;
            if fam_count >= max_members {
                tx.rollback().await?;
                return Ok(InsertMemberOutcome::FamilyFull);
            }
            let user_fam_count: i64 = sqlx::query_scalar(
                "SELECT COUNT(DISTINCT family_id) FROM family_members WHERE user_id = ?",
            )
            .bind(user_id)
            .fetch_one(&mut *tx)
            .await?;
            if user_fam_count >= MAX_FAMILIES_PER_USER {
                tx.rollback().await?;
                return Ok(InsertMemberOutcome::UserLimitReached);
            }
            sqlx::query(
                "INSERT INTO family_members (family_id, user_id, role, joined_at) VALUES (?, ?, ?, ?)",
            )
            .bind(family_id)
            .bind(user_id)
            .bind(role)
            .bind(now)
            .execute(&mut *tx)
            .await?;
            tx.commit().await?;
            Ok(InsertMemberOutcome::Inserted)
        }
        DbPool::Postgres(p) => {
            let mut tx = p.begin().await?;
            // Serialize concurrent joins for the same user and same family
            sqlx::query("SELECT pg_advisory_xact_lock($1)")
                .bind(user_id)
                .execute(&mut *tx)
                .await?;
            let _ = sqlx::query("SELECT id FROM families WHERE id = $1 FOR UPDATE")
                .bind(family_id)
                .fetch_optional(&mut *tx)
                .await?;
            let existing_role: Option<String> = sqlx::query_scalar(
                "SELECT role FROM family_members WHERE family_id = $1 AND user_id = $2",
            )
            .bind(family_id)
            .bind(user_id as i32)
            .fetch_optional(&mut *tx)
            .await?;
            if let Some(r) = existing_role {
                tx.commit().await?;
                return Ok(InsertMemberOutcome::AlreadyMember(r));
            }
            let fam_count: i64 = sqlx::query_scalar(
                "SELECT CAST(COUNT(*) AS BIGINT) FROM family_members WHERE family_id = $1",
            )
            .bind(family_id)
            .fetch_one(&mut *tx)
            .await?;
            if fam_count >= max_members {
                tx.rollback().await?;
                return Ok(InsertMemberOutcome::FamilyFull);
            }
            let user_fam_count: i64 = sqlx::query_scalar(
                "SELECT CAST(COUNT(DISTINCT family_id) AS BIGINT) FROM family_members WHERE user_id = $1",
            )
            .bind(user_id as i32)
            .fetch_one(&mut *tx)
            .await?;
            if user_fam_count >= MAX_FAMILIES_PER_USER {
                tx.rollback().await?;
                return Ok(InsertMemberOutcome::UserLimitReached);
            }
            sqlx::query(
                "INSERT INTO family_members (family_id, user_id, role, joined_at) VALUES ($1, $2, $3, $4)",
            )
            .bind(family_id)
            .bind(user_id as i32)
            .bind(role)
            .bind(now)
            .execute(&mut *tx)
            .await?;
            tx.commit().await?;
            Ok(InsertMemberOutcome::Inserted)
        }
    }
}

pub async fn revoke_user_session(
    pool: &DbPool,
    session_id: &str,
    user_id: i64,
) -> Result<(), sqlx::Error> {
    let now = Utc::now();
    match pool {
        DbPool::Sqlite(p) => {
            sqlx::query(
                "UPDATE user_sessions SET revoked_at = ? WHERE session_id = ? AND user_id = ? AND revoked_at IS NULL",
            )
            .bind(now)
            .bind(session_id)
            .bind(user_id)
            .execute(p)
            .await?;
        }
        DbPool::Postgres(p) => {
            sqlx::query(
                "UPDATE user_sessions SET revoked_at = $1 WHERE session_id = $2 AND user_id = $3 AND revoked_at IS NULL",
            )
            .bind(now)
            .bind(session_id)
            .bind(user_id as i32)
            .execute(p)
            .await?;
        }
    }
    Ok(())
}

/// Revokes all active sessions for a user (used on password reset and member removal).
pub async fn revoke_all_user_sessions(pool: &DbPool, user_id: i64) -> Result<(), sqlx::Error> {
    let now = Utc::now();
    match pool {
        DbPool::Sqlite(p) => {
            let jtis: Vec<String> = sqlx::query_scalar(
                "SELECT token_jti FROM user_sessions WHERE user_id = ? AND revoked_at IS NULL AND token_jti IS NOT NULL",
            )
            .bind(user_id)
            .fetch_all(p)
            .await?;
            for jti in jtis {
                let _ = sqlx::query("INSERT OR IGNORE INTO revoked_tokens (jti) VALUES (?)")
                    .bind(jti)
                    .execute(p)
                    .await;
            }
            sqlx::query(
                "UPDATE user_sessions SET revoked_at = ? WHERE user_id = ? AND revoked_at IS NULL",
            )
            .bind(now)
            .bind(user_id)
            .execute(p)
            .await?;
        }
        DbPool::Postgres(p) => {
            let jtis: Vec<String> = sqlx::query_scalar(
                "SELECT token_jti FROM user_sessions WHERE user_id = $1 AND revoked_at IS NULL AND token_jti IS NOT NULL",
            )
            .bind(user_id as i32)
            .fetch_all(p)
            .await?;
            for jti in jtis {
                let _ = sqlx::query(
                    "INSERT INTO revoked_tokens (jti) VALUES ($1) ON CONFLICT (jti) DO NOTHING",
                )
                .bind(jti)
                .execute(p)
                .await;
            }
            sqlx::query(
                "UPDATE user_sessions SET revoked_at = $1 WHERE user_id = $2 AND revoked_at IS NULL",
            )
            .bind(now)
            .bind(user_id as i32)
            .execute(p)
            .await?;
        }
    }
    Ok(())
}

pub async fn get_family_by_id(
    pool: &DbPool,
    family_id: &str,
) -> Result<Option<FamilyRow>, sqlx::Error> {
    match pool {
        DbPool::Sqlite(p) => {
            let row = sqlx::query("SELECT * FROM families WHERE id = ?")
                .bind(family_id)
                .fetch_optional(p)
                .await?;
            Ok(row.as_ref().map(map_family_sq))
        }
        DbPool::Postgres(p) => {
            let row = sqlx::query("SELECT * FROM families WHERE id = $1")
                .bind(family_id)
                .fetch_optional(p)
                .await?;
            Ok(row.as_ref().map(map_family_pg))
        }
    }
}

pub async fn get_folder_for_family(
    pool: &DbPool,
    folder_id: i64,
    family_id: &str,
    include_deleted: bool,
) -> Result<Option<FolderRow>, sqlx::Error> {
    match pool {
        DbPool::Sqlite(p) => {
            let sql = if include_deleted {
                "SELECT * FROM folders WHERE id = ? AND family_id = ?"
            } else {
                "SELECT * FROM folders WHERE id = ? AND family_id = ? AND deleted_at IS NULL"
            };
            let row = sqlx::query(sql)
                .bind(folder_id)
                .bind(family_id)
                .fetch_optional(p)
                .await?;
            Ok(row.as_ref().map(map_folder_sq))
        }
        DbPool::Postgres(p) => {
            let sql = if include_deleted {
                "SELECT * FROM folders WHERE id = $1 AND family_id = $2"
            } else {
                "SELECT * FROM folders WHERE id = $1 AND family_id = $2 AND deleted_at IS NULL"
            };
            let row = sqlx::query(sql)
                .bind(folder_id as i32)
                .bind(family_id)
                .fetch_optional(p)
                .await?;
            Ok(row.as_ref().map(map_folder_pg))
        }
    }
}

pub async fn get_file_for_family(
    pool: &DbPool,
    file_id: i64,
    family_id: &str,
    include_deleted: bool,
) -> Result<Option<FileRow>, sqlx::Error> {
    match pool {
        DbPool::Sqlite(p) => {
            let sql = if include_deleted {
                "SELECT f.*, u.email AS uploader_email FROM files f LEFT JOIN users u ON u.id = f.uploader_id WHERE f.id = ? AND f.family_id = ?"
            } else {
                "SELECT f.*, u.email AS uploader_email FROM files f LEFT JOIN users u ON u.id = f.uploader_id WHERE f.id = ? AND f.family_id = ? AND f.deleted_at IS NULL"
            };
            let row = sqlx::query(sql)
                .bind(file_id)
                .bind(family_id)
                .fetch_optional(p)
                .await?;
            Ok(row.as_ref().map(map_file_sq))
        }
        DbPool::Postgres(p) => {
            let sql = if include_deleted {
                "SELECT f.*, u.email AS uploader_email FROM files f LEFT JOIN users u ON u.id = f.uploader_id WHERE f.id = $1 AND f.family_id = $2"
            } else {
                "SELECT f.*, u.email AS uploader_email FROM files f LEFT JOIN users u ON u.id = f.uploader_id WHERE f.id = $1 AND f.family_id = $2 AND f.deleted_at IS NULL"
            };
            let row = sqlx::query(sql)
                .bind(file_id as i32)
                .bind(family_id)
                .fetch_optional(p)
                .await?;
            Ok(row.as_ref().map(map_file_pg))
        }
    }
}

pub async fn get_storage_account(
    pool: &DbPool,
    account_id: i64,
) -> Result<Option<StorageAccountRow>, sqlx::Error> {
    match pool {
        DbPool::Sqlite(p) => {
            let row = sqlx::query("SELECT * FROM storage_accounts WHERE id = ?")
                .bind(account_id)
                .fetch_optional(p)
                .await?;
            Ok(row.as_ref().map(map_account_sq))
        }
        DbPool::Postgres(p) => {
            let row = sqlx::query("SELECT * FROM storage_accounts WHERE id = $1")
                .bind(account_id as i32)
                .fetch_optional(p)
                .await?;
            Ok(row.as_ref().map(map_account_pg))
        }
    }
}

pub async fn list_storage_accounts(
    pool: &DbPool,
    family_id: &str,
    only_active: bool,
) -> Result<Vec<StorageAccountRow>, sqlx::Error> {
    match pool {
        DbPool::Sqlite(p) => {
            let sql = if only_active {
                "SELECT * FROM storage_accounts WHERE family_id = ? AND status = 'active' ORDER BY priority ASC, created_at ASC"
            } else {
                "SELECT * FROM storage_accounts WHERE family_id = ? ORDER BY priority ASC, created_at ASC"
            };
            let rows = sqlx::query(sql).bind(family_id).fetch_all(p).await?;
            Ok(rows.iter().map(map_account_sq).collect())
        }
        DbPool::Postgres(p) => {
            let sql = if only_active {
                "SELECT * FROM storage_accounts WHERE family_id = $1 AND status = 'active' ORDER BY priority ASC, created_at ASC"
            } else {
                "SELECT * FROM storage_accounts WHERE family_id = $1 ORDER BY priority ASC, created_at ASC"
            };
            let rows = sqlx::query(sql).bind(family_id).fetch_all(p).await?;
            Ok(rows.iter().map(map_account_pg).collect())
        }
    }
}

pub async fn get_shared_file_ids(
    pool: &DbPool,
    family_id: &str,
) -> Result<std::collections::HashSet<i64>, sqlx::Error> {
    let mut set = std::collections::HashSet::new();
    match pool {
        DbPool::Sqlite(p) => {
            let rows = sqlx::query("SELECT DISTINCT file_id FROM shared_links WHERE family_id = ?")
                .bind(family_id)
                .fetch_all(p)
                .await?;
            for r in rows {
                set.insert(r.get::<i64, _>("file_id"));
            }
        }
        DbPool::Postgres(p) => {
            let rows =
                sqlx::query("SELECT DISTINCT file_id FROM shared_links WHERE family_id = $1")
                    .bind(family_id)
                    .fetch_all(p)
                    .await?;
            for r in rows {
                set.insert(pg_i64(&r, "file_id"));
            }
        }
    }
    Ok(set)
}

pub async fn family_used_bytes(pool: &DbPool, family_id: &str) -> Result<i64, sqlx::Error> {
    match pool {
        DbPool::Sqlite(p) => {
            let row = sqlx::query(
                "SELECT COALESCE(SUM(size_bytes), 0) AS total FROM files WHERE family_id = ? AND deleted_at IS NULL",
            )
            .bind(family_id)
            .fetch_one(p)
            .await?;
            Ok(row.try_get::<i64, _>("total").unwrap_or(0))
        }
        DbPool::Postgres(p) => {
            let row = sqlx::query(
                "SELECT CAST(COALESCE(SUM(size_bytes), 0) AS BIGINT) AS total FROM files WHERE family_id = $1 AND deleted_at IS NULL",
            )
            .bind(family_id)
            .fetch_one(p)
            .await?;
            Ok(row.try_get::<i64, _>("total").unwrap_or(0))
        }
    }
}

pub async fn famdoc_used_by_account(
    pool: &DbPool,
    family_id: &str,
) -> Result<std::collections::HashMap<i64, i64>, sqlx::Error> {
    let mut map = std::collections::HashMap::new();
    match pool {
        DbPool::Sqlite(p) => {
            let rows = sqlx::query(
                "SELECT storage_account_id, COALESCE(SUM(size_bytes), 0) AS total
                 FROM files
                 WHERE family_id = ? AND deleted_at IS NULL AND storage_account_id IS NOT NULL
                 GROUP BY storage_account_id",
            )
            .bind(family_id)
            .fetch_all(p)
            .await?;
            for r in rows {
                let aid: i64 = r.try_get("storage_account_id").unwrap_or(0);
                let total: i64 = r.try_get("total").unwrap_or(0);
                if aid > 0 {
                    map.insert(aid, total.max(0));
                }
            }
        }
        DbPool::Postgres(p) => {
            let rows = sqlx::query(
                "SELECT storage_account_id, CAST(COALESCE(SUM(size_bytes), 0) AS BIGINT) AS total
                 FROM files
                 WHERE family_id = $1 AND deleted_at IS NULL AND storage_account_id IS NOT NULL
                 GROUP BY storage_account_id",
            )
            .bind(family_id)
            .fetch_all(p)
            .await?;
            for r in rows {
                let aid = pg_i64(&r, "storage_account_id");
                let total: i64 = r.try_get("total").unwrap_or(0);
                if aid > 0 {
                    map.insert(aid, total.max(0));
                }
            }
        }
    }
    Ok(map)
}

#[derive(Debug, Clone, Default)]
pub struct AccountQuotaBreakdown {
    pub raw_capacity_bytes: Option<i64>,
    pub drive_used_bytes: i64,
    pub famdoc_used_bytes: i64,
    pub other_used_bytes: i64,
    pub available_bytes: Option<i64>,
    pub effective_capacity_bytes: Option<i64>,
}

#[derive(Debug, Clone, Default)]
pub struct FamilyStorageSummary {
    pub famdoc_used_bytes: i64,
    pub raw_capacity_bytes: i64,
    pub drive_used_bytes: i64,
    pub other_used_bytes: i64,
    pub available_bytes: i64,
    pub effective_capacity_bytes: i64,
    pub has_unlimited_account: bool,
    pub uses_pooled_drives: bool,
    pub by_account: std::collections::HashMap<i64, AccountQuotaBreakdown>,
}

/// Computes available-space-based FamDoc storage pool metrics across all accounts.
///
/// For each active Google Drive account with a finite quota limit:
///   `available = max(0, quota_total - quota_used)`
///   `other_used = max(0, quota_used - famdoc_used_on_account)`
///   `effective_capacity = available + famdoc_used_on_account`
///
/// For the family pool (when pooling is active and at least one finite Drive exists):
///   `available_bytes = sum(available across active finite accounts)`
///   `effective_capacity_bytes = available_bytes + famdoc_used_bytes`
pub async fn compute_family_storage_summary(
    pool: &DbPool,
    family: &FamilyRow,
    all_accounts: &[StorageAccountRow],
) -> Result<FamilyStorageSummary, sqlx::Error> {
    let famdoc_used_bytes = family_used_bytes(pool, &family.id).await?.max(0);
    let per_acct_famdoc = famdoc_used_by_account(pool, &family.id).await?;

    let mut by_account = std::collections::HashMap::with_capacity(all_accounts.len());
    let mut finite_active_count = 0usize;
    let mut raw_capacity_sum = 0i64;
    let mut drive_used_sum = 0i64;
    let mut other_used_sum = 0i64;
    let mut available_sum = 0i64;
    let mut has_unlimited_account = false;

    for acct in all_accounts {
        let famdoc_used = per_acct_famdoc.get(&acct.id).copied().unwrap_or(0).max(0);
        let drive_used = acct.cached_quota_used.unwrap_or(0).max(0);
        let other_used = (drive_used - famdoc_used).max(0);

        let breakdown = if let Some(limit) = acct.cached_quota_total.filter(|&l| l > 0) {
            let avail = (limit - drive_used).max(0);
            if acct.status == "active" {
                finite_active_count += 1;
                raw_capacity_sum = raw_capacity_sum.saturating_add(limit);
                drive_used_sum = drive_used_sum.saturating_add(drive_used);
                other_used_sum = other_used_sum.saturating_add(other_used);
                available_sum = available_sum.saturating_add(avail);
            }
            AccountQuotaBreakdown {
                raw_capacity_bytes: Some(limit),
                drive_used_bytes: drive_used,
                famdoc_used_bytes: famdoc_used,
                other_used_bytes: other_used,
                available_bytes: Some(avail),
                effective_capacity_bytes: Some(avail.saturating_add(famdoc_used)),
            }
        } else {
            if acct.status == "active"
                && acct.cached_quota_total.is_none()
                && acct.quota_checked_at.is_some()
            {
                has_unlimited_account = true;
            }
            AccountQuotaBreakdown {
                raw_capacity_bytes: None,
                drive_used_bytes: drive_used,
                famdoc_used_bytes: famdoc_used,
                other_used_bytes: other_used,
                available_bytes: None,
                effective_capacity_bytes: None,
            }
        };

        by_account.insert(acct.id, breakdown);
    }

    let uses_pooled_drives =
        family.storage_provider.as_deref() != Some("local") && finite_active_count > 0;

    if uses_pooled_drives {
        Ok(FamilyStorageSummary {
            famdoc_used_bytes,
            raw_capacity_bytes: raw_capacity_sum,
            drive_used_bytes: drive_used_sum,
            other_used_bytes: other_used_sum,
            available_bytes: available_sum,
            effective_capacity_bytes: available_sum.saturating_add(famdoc_used_bytes),
            has_unlimited_account,
            uses_pooled_drives: true,
            by_account,
        })
    } else {
        let fallback = family.storage_quota_bytes.max(0);
        let avail = (fallback - famdoc_used_bytes).max(0);
        Ok(FamilyStorageSummary {
            famdoc_used_bytes,
            raw_capacity_bytes: fallback,
            drive_used_bytes: famdoc_used_bytes,
            other_used_bytes: 0,
            available_bytes: avail,
            effective_capacity_bytes: fallback,
            has_unlimited_account: family.storage_provider.as_deref() != Some("local")
                && has_unlimited_account,
            uses_pooled_drives: false,
            by_account,
        })
    }
}

pub async fn folder_stats(
    pool: &DbPool,
    folder_id: i64,
    fallback_created: DateTime<Utc>,
) -> Result<(i64, i64, DateTime<Utc>), sqlx::Error> {
    match pool {
        DbPool::Sqlite(p) => {
            let row = sqlx::query(
                "SELECT COUNT(id) AS cnt, COALESCE(SUM(size_bytes), 0) AS total, MAX(upload_date) AS max_dt
                 FROM files WHERE folder_id = ? AND deleted_at IS NULL",
            )
            .bind(folder_id)
            .fetch_one(p)
            .await?;
            let cnt: i64 = row.try_get("cnt").unwrap_or(0);
            let total: i64 = row.try_get("total").unwrap_or(0);
            let last_mod = sq_opt_dt(&row, "max_dt")
                .map(|d| d.max(fallback_created))
                .unwrap_or(fallback_created);
            Ok((cnt, total, last_mod))
        }
        DbPool::Postgres(p) => {
            let row = sqlx::query(
                "SELECT COUNT(id) AS cnt, CAST(COALESCE(SUM(size_bytes), 0) AS BIGINT) AS total, MAX(upload_date) AS max_dt
                 FROM files WHERE folder_id = $1 AND deleted_at IS NULL",
            )
            .bind(folder_id as i32)
            .fetch_one(p)
            .await?;
            let cnt: i64 = pg_i64(&row, "cnt");
            let total: i64 = row.try_get("total").unwrap_or(0);
            let last_mod = pg_opt_dt(&row, "max_dt")
                .map(|d| d.max(fallback_created))
                .unwrap_or(fallback_created);
            Ok((cnt, total, last_mod))
        }
    }
}

pub fn parse_account_folder_ids(raw: Option<&str>) -> std::collections::HashMap<String, String> {
    raw.and_then(|s| serde_json::from_str::<std::collections::HashMap<String, String>>(s).ok())
        .unwrap_or_default()
}

pub fn serialize_file_value(
    file: &FileRow,
    is_shared: bool,
    preview_token: Option<String>,
) -> Value {
    let (safe_name, safe_type) = crate::services::mime::resolve_download_filename_and_type(
        &file.filename,
        Some(&file.file_type),
        None,
    );
    serde_json::json!({
        "id": file.id,
        "filename": safe_name,
        "file_type": safe_type,
        "size_bytes": file.size_bytes,
        "file_size": file.size_bytes,
        "uploader_id": file.uploader_id,
        "uploader_email": file.uploader_email,
        "folder_id": file.folder_id,
        "family_id": file.family_id,
        "upload_date": file.upload_date,
        "created_at": file.upload_date,
        "storage_provider": file.storage_provider,
        "cloud_file_id": file.effective_file_id().unwrap_or(""),
        "cloud_link": file.cloud_link,
        "is_shared": is_shared,
        "preview_token": preview_token,
    })
}

pub fn serialize_folder_value(
    folder: &FolderRow,
    file_count: i64,
    total_size_bytes: i64,
    last_modified: DateTime<Utc>,
) -> Value {
    serde_json::json!({
        "id": folder.id,
        "name": folder.name,
        "parent_id": folder.parent_id,
        "family_id": folder.family_id,
        "created_at": folder.created_at,
        "file_count": file_count,
        "total_size_bytes": total_size_bytes,
        "last_modified": last_modified,
        "cloud_folder_id": folder.cloud_folder_id,
    })
}

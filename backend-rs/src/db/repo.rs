//! Dual-dialect (SQLite WAL + PostgreSQL) repository helpers for all 10 FamDoc tables.
//! Handles PG `INT4`/`BIGINT`/`TIMESTAMPTZ`/`BOOLEAN` vs SQLite `INT8`/`DATETIME`/`INTEGER` cleanly.

use crate::db::models::{
    parse_db_timestamp, FamilyRow, FileRow, FolderRow, SharedLinkRow, StorageAccountRow, UserRow,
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

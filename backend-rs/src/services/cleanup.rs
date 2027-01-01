use crate::db::models::FileRow;
use crate::db::repo::map_file_pg;
use crate::db::repo::map_file_sq;
use crate::db::DbPool;
use crate::storage::StorageManager;
use chrono::{Duration, Utc};

/// Purge soft-deleted files and folders older than `retention_days` (default 30 days).
pub async fn purge_old_recycle_bin_items(
    db: &DbPool,
    storage: &StorageManager,
    retention_days: i64,
) {
    let cutoff = Utc::now() - Duration::days(retention_days);

    let old_files: Vec<FileRow> = match db {
        DbPool::Sqlite(p) => sqlx::query(
            "SELECT f.*, NULL AS uploader_email FROM files f WHERE f.deleted_at IS NOT NULL AND f.deleted_at < ?",
        )
        .bind(cutoff)
        .fetch_all(p)
        .await
        .map(|rs| rs.iter().map(map_file_sq).collect())
        .unwrap_or_default(),
        DbPool::Postgres(p) => sqlx::query(
            "SELECT f.*, NULL AS uploader_email FROM files f WHERE f.deleted_at IS NOT NULL AND f.deleted_at < $1",
        )
        .bind(cutoff)
        .fetch_all(p)
        .await
        .map(|rs| rs.iter().map(map_file_pg).collect())
        .unwrap_or_default(),
    };

    if !old_files.is_empty() {
        tracing::info!(
            "Cleanup job: purging {} soft-deleted files older than {retention_days} days",
            old_files.len()
        );
        for file in old_files {
            storage.delete_cloud_file(db, &file).await;
            if let Some(acct_id) = file.storage_account_id {
                let _ = decrement_account_quota(db, acct_id, file.size_bytes).await;
            }
            match db {
                DbPool::Sqlite(p) => {
                    let _ = sqlx::query("DELETE FROM files WHERE id = ?")
                        .bind(file.id)
                        .execute(p)
                        .await;
                }
                DbPool::Postgres(p) => {
                    let _ = sqlx::query("DELETE FROM files WHERE id = $1")
                        .bind(file.id as i32)
                        .execute(p)
                        .await;
                }
            }
        }
    }

    match db {
        DbPool::Sqlite(p) => {
            let _ =
                sqlx::query("DELETE FROM folders WHERE deleted_at IS NOT NULL AND deleted_at < ?")
                    .bind(cutoff)
                    .execute(p)
                    .await;
        }
        DbPool::Postgres(p) => {
            let _ =
                sqlx::query("DELETE FROM folders WHERE deleted_at IS NOT NULL AND deleted_at < $1")
                    .bind(cutoff)
                    .execute(p)
                    .await;
        }
    }
}

pub async fn decrement_account_quota(
    db: &DbPool,
    acct_id: i64,
    size_bytes: i64,
) -> Result<(), sqlx::Error> {
    match db {
        DbPool::Sqlite(p) => {
            sqlx::query(
                "UPDATE storage_accounts SET cached_quota_used = MAX(0, COALESCE(cached_quota_used, 0) - ?) WHERE id = ?",
            )
            .bind(size_bytes)
            .bind(acct_id)
            .execute(p)
            .await?;
        }
        DbPool::Postgres(p) => {
            sqlx::query(
                "UPDATE storage_accounts SET cached_quota_used = GREATEST(0, COALESCE(cached_quota_used, 0) - $1) WHERE id = $2",
            )
            .bind(size_bytes)
            .bind(acct_id as i32)
            .execute(p)
            .await?;
        }
    }
    Ok(())
}

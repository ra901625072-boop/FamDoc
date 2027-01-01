use crate::db::models::FileRow;
use crate::db::repo::{
    get_family_by_id, get_file_for_family, get_folder_for_family, get_storage_account, map_file_pg,
    map_file_sq, map_folder_pg, map_folder_sq, parse_account_folder_ids,
};
use crate::db::DbPool;
use crate::error::{AppError, AppResult};
use crate::middleware::auth::require_session;
use crate::middleware::client_ip::ClientIp;
use crate::services::audit::log_action;
use crate::services::cleanup::decrement_account_quota;
use crate::state::AppState;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use serde_json::{json, Value};

pub async fn get_recycle_bin(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> AppResult<Json<Value>> {
    let user = require_session(&state, &headers).await?;
    let Some(family_id) = user.family_id.as_deref() else {
        return Err(AppError::bad_request("User has not joined a family yet."));
    };

    let files: Vec<Value> = match &state.db {
        DbPool::Sqlite(p) => sqlx::query(
            "SELECT f.*, NULL AS uploader_email FROM files f WHERE f.family_id = ? AND f.deleted_at IS NOT NULL",
        )
        .bind(family_id)
        .fetch_all(p)
        .await?
        .iter()
        .map(map_file_sq)
        .map(|f| {
            json!({
                "id": f.id,
                "filename": f.filename,
                "file_type": f.file_type,
                "size_bytes": f.size_bytes,
                "uploader_id": f.uploader_id,
                "folder_id": f.folder_id,
                "upload_date": f.upload_date,
                "deleted_at": f.deleted_at,
            })
        })
        .collect(),
        DbPool::Postgres(p) => sqlx::query(
            "SELECT f.*, NULL AS uploader_email FROM files f WHERE f.family_id = $1 AND f.deleted_at IS NOT NULL",
        )
        .bind(family_id)
        .fetch_all(p)
        .await?
        .iter()
        .map(map_file_pg)
        .map(|f| {
            json!({
                "id": f.id,
                "filename": f.filename,
                "file_type": f.file_type,
                "size_bytes": f.size_bytes,
                "uploader_id": f.uploader_id,
                "folder_id": f.folder_id,
                "upload_date": f.upload_date,
                "deleted_at": f.deleted_at,
            })
        })
        .collect(),
    };

    let folders: Vec<Value> = match &state.db {
        DbPool::Sqlite(p) => {
            sqlx::query("SELECT * FROM folders WHERE family_id = ? AND deleted_at IS NOT NULL")
                .bind(family_id)
                .fetch_all(p)
                .await?
                .iter()
                .map(map_folder_sq)
                .map(|f| {
                    json!({
                        "id": f.id,
                        "name": f.name,
                        "parent_id": f.parent_id,
                        "created_at": f.created_at,
                        "deleted_at": f.deleted_at,
                    })
                })
                .collect()
        }
        DbPool::Postgres(p) => {
            sqlx::query("SELECT * FROM folders WHERE family_id = $1 AND deleted_at IS NOT NULL")
                .bind(family_id)
                .fetch_all(p)
                .await?
                .iter()
                .map(map_folder_pg)
                .map(|f| {
                    json!({
                        "id": f.id,
                        "name": f.name,
                        "parent_id": f.parent_id,
                        "created_at": f.created_at,
                        "deleted_at": f.deleted_at,
                    })
                })
                .collect()
        }
    };

    Ok(Json(json!({ "files": files, "folders": folders })))
}

fn restore_folder_recursive<'a>(
    pool: &'a DbPool,
    folder_id: i64,
    batch_id: Option<&'a str>,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), sqlx::Error>> + Send + 'a>> {
    Box::pin(async move {
        match pool {
            DbPool::Sqlite(p) => {
                sqlx::query(
                    "UPDATE folders SET deleted_at = NULL, deletion_batch_id = NULL WHERE id = ?",
                )
                .bind(folder_id)
                .execute(p)
                .await?;
            }
            DbPool::Postgres(p) => {
                sqlx::query(
                    "UPDATE folders SET deleted_at = NULL, deletion_batch_id = NULL WHERE id = $1",
                )
                .bind(folder_id as i32)
                .execute(p)
                .await?;
            }
        }

        let subs: Vec<i64> = match (pool, batch_id) {
            (DbPool::Sqlite(p), Some(bid)) => {
                sqlx::query("UPDATE files SET deleted_at = NULL, deletion_batch_id = NULL WHERE folder_id = ? AND deletion_batch_id = ?")
                    .bind(folder_id).bind(bid).execute(p).await?;
                sqlx::query_scalar(
                    "SELECT id FROM folders WHERE parent_id = ? AND deletion_batch_id = ?",
                )
                .bind(folder_id)
                .bind(bid)
                .fetch_all(p)
                .await?
            }
            (DbPool::Sqlite(p), None) => {
                sqlx::query("UPDATE files SET deleted_at = NULL, deletion_batch_id = NULL WHERE folder_id = ?")
                    .bind(folder_id).execute(p).await?;
                sqlx::query_scalar("SELECT id FROM folders WHERE parent_id = ?")
                    .bind(folder_id)
                    .fetch_all(p)
                    .await?
            }
            (DbPool::Postgres(p), Some(bid)) => {
                sqlx::query("UPDATE files SET deleted_at = NULL, deletion_batch_id = NULL WHERE folder_id = $1 AND deletion_batch_id = $2")
                    .bind(folder_id as i32).bind(bid).execute(p).await?;
                sqlx::query_scalar("SELECT CAST(id AS BIGINT) FROM folders WHERE parent_id = $1 AND deletion_batch_id = $2")
                    .bind(folder_id as i32).bind(bid).fetch_all(p).await?
            }
            (DbPool::Postgres(p), None) => {
                sqlx::query("UPDATE files SET deleted_at = NULL, deletion_batch_id = NULL WHERE folder_id = $1")
                    .bind(folder_id as i32).execute(p).await?;
                sqlx::query_scalar("SELECT CAST(id AS BIGINT) FROM folders WHERE parent_id = $1")
                    .bind(folder_id as i32)
                    .fetch_all(p)
                    .await?
            }
        };

        for sub_id in subs {
            restore_folder_recursive(pool, sub_id, batch_id).await?;
        }
        Ok(())
    })
}

pub async fn restore_item(
    State(state): State<AppState>,
    headers: HeaderMap,
    ClientIp(ip): ClientIp,
    Path((item_type, item_id)): Path<(String, i64)>,
) -> AppResult<Json<Value>> {
    let user = require_session(&state, &headers).await?;
    let family_id = user
        .family_id
        .as_deref()
        .ok_or_else(|| AppError::not_found("Resource not found"))?;

    match item_type.as_str() {
        "file" => {
            let file = get_file_for_family(&state.db, item_id, family_id, true)
                .await?
                .ok_or_else(|| AppError::not_found("File not found"))?;
            if file.deleted_at.is_some() {
                match &state.db {
                    DbPool::Sqlite(p) => {
                        sqlx::query("UPDATE files SET deleted_at = NULL, deletion_batch_id = NULL WHERE id = ?")
                            .bind(item_id).execute(p).await?;
                    }
                    DbPool::Postgres(p) => {
                        sqlx::query("UPDATE files SET deleted_at = NULL, deletion_batch_id = NULL WHERE id = $1")
                            .bind(item_id as i32).execute(p).await?;
                    }
                }
                log_action(
                    &state.db,
                    "RESTORE_FILE",
                    Some(user.id),
                    Some(family_id),
                    &ip,
                    Some(&format!("Restored file: {}", file.filename)),
                )
                .await;
                state.caches.invalidate_family(family_id);
            }
            Ok(Json(json!({
                "message": format!("Successfully restored file: {}", file.filename)
            })))
        }
        "folder" => {
            let folder = get_folder_for_family(&state.db, item_id, family_id, true)
                .await?
                .ok_or_else(|| AppError::not_found("Folder not found"))?;
            if folder.deleted_at.is_some() {
                restore_folder_recursive(&state.db, item_id, folder.deletion_batch_id.as_deref())
                    .await?;
                log_action(
                    &state.db,
                    "RESTORE_FOLDER",
                    Some(user.id),
                    Some(family_id),
                    &ip,
                    Some(&format!("Restored folder: {}", folder.name)),
                )
                .await;
                state.caches.invalidate_family(family_id);
            }
            Ok(Json(json!({
                "message": format!("Successfully restored folder: {}", folder.name)
            })))
        }
        _ => Err(AppError::bad_request(
            "Invalid item type (must be 'file' or 'folder')",
        )),
    }
}

fn purge_folder_recursive<'a>(
    state: &'a AppState,
    folder_id: i64,
    family_id: &'a str,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), sqlx::Error>> + Send + 'a>> {
    Box::pin(async move {
        let subfolders: Vec<i64> = match &state.db {
            DbPool::Sqlite(p) => {
                sqlx::query_scalar("SELECT id FROM folders WHERE parent_id = ?")
                    .bind(folder_id)
                    .fetch_all(p)
                    .await?
            }
            DbPool::Postgres(p) => {
                sqlx::query_scalar("SELECT CAST(id AS BIGINT) FROM folders WHERE parent_id = $1")
                    .bind(folder_id as i32)
                    .fetch_all(p)
                    .await?
            }
        };
        for sub_id in subfolders {
            purge_folder_recursive(state, sub_id, family_id).await?;
        }

        let files: Vec<FileRow> = match &state.db {
            DbPool::Sqlite(p) => {
                sqlx::query("SELECT f.*, NULL AS uploader_email FROM files f WHERE f.folder_id = ?")
                    .bind(folder_id)
                    .fetch_all(p)
                    .await?
                    .iter()
                    .map(map_file_sq)
                    .collect()
            }
            DbPool::Postgres(p) => sqlx::query(
                "SELECT f.*, NULL AS uploader_email FROM files f WHERE f.folder_id = $1",
            )
            .bind(folder_id as i32)
            .fetch_all(p)
            .await?
            .iter()
            .map(map_file_pg)
            .collect(),
        };

        for file in files {
            state.storage.delete_cloud_file(&state.db, &file).await;
            if let Some(aid) = file.storage_account_id {
                let _ = decrement_account_quota(&state.db, aid, file.size_bytes).await;
            }
            match &state.db {
                DbPool::Sqlite(p) => {
                    sqlx::query("DELETE FROM files WHERE id = ?")
                        .bind(file.id)
                        .execute(p)
                        .await?;
                }
                DbPool::Postgres(p) => {
                    sqlx::query("DELETE FROM files WHERE id = $1")
                        .bind(file.id as i32)
                        .execute(p)
                        .await?;
                }
            }
        }

        if let Ok(Some(folder)) = get_folder_for_family(&state.db, folder_id, family_id, true).await
        {
            let mappings = parse_account_folder_ids(folder.account_folder_ids_raw.as_deref());
            if !mappings.is_empty() {
                for (aid_s, cfid) in mappings {
                    if let Ok(aid) = aid_s.parse::<i64>() {
                        if let Ok(Some(acct)) = get_storage_account(&state.db, aid).await {
                            let mut cfg = state.storage.decrypt_account_config(&acct);
                            let _ = state
                                .storage
                                .google
                                .delete_file(&mut cfg, &cfid, Some(&state.db), &state.fernet)
                                .await;
                        }
                    }
                }
            } else if let Some(ref gfid) = folder.google_drive_folder_id {
                if let Ok(Some(fam)) = get_family_by_id(&state.db, family_id).await {
                    let mut gcfg = state.storage.decrypt_family_config(&fam);
                    let _ = state
                        .storage
                        .google
                        .delete_file(&mut gcfg, gfid, Some(&state.db), &state.fernet)
                        .await;
                }
            }
            match &state.db {
                DbPool::Sqlite(p) => {
                    sqlx::query("DELETE FROM folders WHERE id = ?")
                        .bind(folder_id)
                        .execute(p)
                        .await?;
                }
                DbPool::Postgres(p) => {
                    sqlx::query("DELETE FROM folders WHERE id = $1")
                        .bind(folder_id as i32)
                        .execute(p)
                        .await?;
                }
            }
        }
        Ok(())
    })
}

pub async fn purge_item(
    State(state): State<AppState>,
    headers: HeaderMap,
    ClientIp(ip): ClientIp,
    Path((item_type, item_id)): Path<(String, i64)>,
) -> AppResult<StatusCode> {
    let user = require_session(&state, &headers).await?;
    if user.role != "admin" {
        return Err(AppError::forbidden(
            "Only family administrators can permanently delete items from the recycle bin.",
        ));
    }
    let family_id = user
        .family_id
        .as_deref()
        .ok_or_else(|| AppError::not_found("Family record not found"))?;

    match item_type.as_str() {
        "file" => {
            let file = get_file_for_family(&state.db, item_id, family_id, true)
                .await?
                .ok_or_else(|| AppError::not_found("File not found"))?;
            if file.deleted_at.is_some() {
                state.storage.delete_cloud_file(&state.db, &file).await;
                if let Some(aid) = file.storage_account_id {
                    let _ = decrement_account_quota(&state.db, aid, file.size_bytes).await;
                }
                match &state.db {
                    DbPool::Sqlite(p) => {
                        sqlx::query("DELETE FROM files WHERE id = ?")
                            .bind(item_id)
                            .execute(p)
                            .await?;
                    }
                    DbPool::Postgres(p) => {
                        sqlx::query("DELETE FROM files WHERE id = $1")
                            .bind(item_id as i32)
                            .execute(p)
                            .await?;
                    }
                }
                log_action(
                    &state.db,
                    "PURGE_FILE",
                    Some(user.id),
                    Some(family_id),
                    &ip,
                    Some(&format!("Permanently deleted file: {}", file.filename)),
                )
                .await;
                state.caches.invalidate_family(family_id);
            }
            Ok(StatusCode::NO_CONTENT)
        }
        "folder" => {
            let folder = get_folder_for_family(&state.db, item_id, family_id, true)
                .await?
                .ok_or_else(|| AppError::not_found("Folder not found"))?;
            if folder.deleted_at.is_some() {
                purge_folder_recursive(&state, item_id, family_id).await?;
                log_action(
                    &state.db,
                    "PURGE_FOLDER",
                    Some(user.id),
                    Some(family_id),
                    &ip,
                    Some(&format!("Permanently deleted folder: {}", folder.name)),
                )
                .await;
                state.caches.invalidate_family(family_id);
            }
            Ok(StatusCode::NO_CONTENT)
        }
        _ => Err(AppError::bad_request(
            "Invalid item type (must be 'file' or 'folder')",
        )),
    }
}

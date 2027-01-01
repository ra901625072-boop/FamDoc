use crate::db::models::FamilyRow;
use crate::db::repo::{
    folder_stats, get_family_by_id, get_folder_for_family, get_storage_account, map_folder_pg,
    map_folder_sq, parse_account_folder_ids, pg_i64, pg_opt_dt, serialize_folder_value, sq_opt_dt,
};
use crate::db::DbPool;
use crate::error::{AppError, AppResult};
use crate::middleware::auth::require_session;
use crate::middleware::client_ip::ClientIp;
use crate::services::audit::log_action;
use crate::services::mime::is_safe_filename;
use crate::state::AppState;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use chrono::Utc;
use serde::Deserialize;
use serde_json::Value;
use sqlx::Row;

#[derive(Debug, Deserialize)]
pub struct FolderCreate {
    pub name: String,
    pub parent_id: Option<i64>,
}

#[derive(Debug, Deserialize)]
pub struct FolderRename {
    pub name: String,
}

#[derive(Debug, Deserialize)]
pub struct FolderMove {
    pub parent_id: Option<i64>,
}

pub async fn get_folders(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> AppResult<Json<Value>> {
    let user = require_session(&state, &headers).await?;
    let Some(family_id) = user.family_id.as_deref() else {
        return Err(AppError::bad_request("User has not joined a family yet."));
    };

    // Bug fix vs Python folders.py:103: check cache BEFORE executing SQL aggregation
    let cache_key = format!("folders:{family_id}");
    if let Some(cached) = state.caches.folder_listing.get(&cache_key) {
        return Ok(Json(cached));
    }

    let list: Vec<Value> = match &state.db {
        DbPool::Sqlite(p) => sqlx::query(
            "SELECT fo.*, COUNT(fi.id) AS file_count, COALESCE(SUM(fi.size_bytes), 0) AS total_size,
                    MAX(fi.upload_date) AS last_modified_file
             FROM folders fo
             LEFT JOIN files fi ON fi.folder_id = fo.id AND fi.deleted_at IS NULL
             WHERE fo.family_id = ? AND fo.deleted_at IS NULL
             GROUP BY fo.id",
        )
        .bind(family_id)
        .fetch_all(p)
        .await?
        .into_iter()
        .map(|r| {
            let folder = map_folder_sq(&r);
            let cnt: i64 = r.try_get("file_count").unwrap_or(0);
            let total: i64 = r.try_get("total_size").unwrap_or(0);
            let last_mod = sq_opt_dt(&r, "last_modified_file").unwrap_or(folder.created_at);
            serialize_folder_value(&folder, cnt, total, last_mod)
        })
        .collect(),
        DbPool::Postgres(p) => sqlx::query(
            "SELECT fo.*, COUNT(fi.id) AS file_count, CAST(COALESCE(SUM(fi.size_bytes), 0) AS BIGINT) AS total_size,
                    MAX(fi.upload_date) AS last_modified_file
             FROM folders fo
             LEFT JOIN files fi ON fi.folder_id = fo.id AND fi.deleted_at IS NULL
             WHERE fo.family_id = $1 AND fo.deleted_at IS NULL
             GROUP BY fo.id",
        )
        .bind(family_id)
        .fetch_all(p)
        .await?
        .into_iter()
        .map(|r| {
            let folder = map_folder_pg(&r);
            let cnt: i64 = pg_i64(&r, "file_count");
            let total: i64 = r.try_get("total_size").unwrap_or(0);
            let last_mod = pg_opt_dt(&r, "last_modified_file").unwrap_or(folder.created_at);
            serialize_folder_value(&folder, cnt, total, last_mod)
        })
        .collect(),
    };

    let val = Value::Array(list);
    state.caches.folder_listing.set(cache_key, val.clone());
    Ok(Json(val))
}

pub async fn create_folder(
    State(state): State<AppState>,
    headers: HeaderMap,
    ClientIp(ip): ClientIp,
    Json(body): Json<FolderCreate>,
) -> AppResult<(StatusCode, Json<Value>)> {
    let user = require_session(&state, &headers).await?;
    let family_id = user
        .family_id
        .as_deref()
        .ok_or_else(|| AppError::not_found("Family record not found"))?;
    let mut family = get_family_by_id(&state.db, family_id)
        .await?
        .ok_or_else(|| AppError::not_found("Family record not found"))?;

    if let Some(pid) = body.parent_id {
        if get_folder_for_family(&state.db, pid, family_id, false)
            .await?
            .is_none()
        {
            return Err(AppError::not_found("Folder not found"));
        }
    }

    let folder_name = body.name.trim();
    if !is_safe_filename(folder_name) {
        return Err(AppError::bad_request(
            "Folder name contains unsupported characters. Use only letters, numbers, spaces, and ._-()[].",
        ));
    }

    state
        .storage
        .initialize_family_storage(&state.db, &mut family)
        .await?;
    let provider_name = family.storage_provider.as_deref().unwrap_or("local");

    let mut google_drive_folder_id: Option<String> = None;
    let cloud_folder_id = if provider_name == "google" {
        match ensure_google_folder_cloud_id(&state, &family, body.parent_id).await {
            Ok(parent_cloud_id) => {
                let mut gcfg = state.storage.decrypt_family_config(&family);
                match state
                    .storage
                    .google
                    .create_folder(
                        &mut gcfg,
                        &parent_cloud_id,
                        folder_name,
                        Some(&state.db),
                        &state.fernet,
                    )
                    .await
                {
                    Ok(cid) => {
                        google_drive_folder_id = Some(cid.clone());
                        Some(cid)
                    }
                    Err(e) => {
                        tracing::warn!(
                            "Cloud folder creation encountered error, buffering locally: {e}"
                        );
                        Some(format!("local_folder_{}", uuid::Uuid::new_v4()))
                    }
                }
            }
            Err(e) => {
                tracing::warn!("Could not resolve parent cloud directory: {e}");
                Some(format!("local_folder_{}", uuid::Uuid::new_v4()))
            }
        }
    } else if provider_name == "r2" {
        Some(format!(
            "r2_folder_{}",
            &uuid::Uuid::new_v4().simple().to_string()[..12]
        ))
    } else {
        Some(format!("local_folder_{}", uuid::Uuid::new_v4()))
    };

    let now = Utc::now();
    let folder = match &state.db {
        DbPool::Sqlite(p) => {
            let res = sqlx::query(
                "INSERT INTO folders (name, parent_id, family_id, created_at, cloud_folder_id, google_drive_folder_id)
                 VALUES (?, ?, ?, ?, ?, ?)",
            )
            .bind(folder_name)
            .bind(body.parent_id)
            .bind(family_id)
            .bind(now)
            .bind(&cloud_folder_id)
            .bind(&google_drive_folder_id)
            .execute(p)
            .await?;
            crate::db::models::FolderRow {
                id: res.last_insert_rowid(),
                name: folder_name.to_string(),
                parent_id: body.parent_id,
                family_id: family_id.to_string(),
                created_at: now,
                deleted_at: None,
                deletion_batch_id: None,
                cloud_folder_id,
                google_drive_folder_id,
                account_folder_ids_raw: None,
            }
        }
        DbPool::Postgres(p) => {
            let row = sqlx::query(
                "INSERT INTO folders (name, parent_id, family_id, created_at, cloud_folder_id, google_drive_folder_id)
                 VALUES ($1, $2, $3, $4, $5, $6) RETURNING *",
            )
            .bind(folder_name)
            .bind(body.parent_id.map(|v| v as i32))
            .bind(family_id)
            .bind(now)
            .bind(&cloud_folder_id)
            .bind(&google_drive_folder_id)
            .fetch_one(p)
            .await?;
            map_folder_pg(&row)
        }
    };

    log_action(
        &state.db,
        "CREATE_FOLDER",
        Some(user.id),
        Some(family_id),
        &ip,
        Some(&format!("Created folder: {}", folder.name)),
    )
    .await;
    state.caches.invalidate_family(family_id);

    Ok((
        StatusCode::CREATED,
        Json(serialize_folder_value(&folder, 0, 0, folder.created_at)),
    ))
}

pub async fn rename_folder(
    State(state): State<AppState>,
    headers: HeaderMap,
    ClientIp(ip): ClientIp,
    Path(folder_id): Path<i64>,
    Json(body): Json<FolderRename>,
) -> AppResult<Json<Value>> {
    let user = require_session(&state, &headers).await?;
    let family_id = user
        .family_id
        .as_deref()
        .ok_or_else(|| AppError::not_found("Folder not found"))?;
    let mut folder = get_folder_for_family(&state.db, folder_id, family_id, false)
        .await?
        .ok_or_else(|| AppError::not_found("Folder not found"))?;

    let old_name = folder.name.clone();
    let new_name = body.name.trim();
    if !is_safe_filename(new_name) {
        return Err(AppError::bad_request(
            "Folder name contains unsupported characters. Use only letters, numbers, spaces, and ._-()[].",
        ));
    }
    let family = get_family_by_id(&state.db, family_id)
        .await?
        .ok_or_else(|| AppError::not_found("Family record not found"))?;

    match &state.db {
        DbPool::Sqlite(p) => {
            sqlx::query("UPDATE folders SET name = ? WHERE id = ?")
                .bind(new_name)
                .bind(folder_id)
                .execute(p)
                .await?;
        }
        DbPool::Postgres(p) => {
            sqlx::query("UPDATE folders SET name = $1 WHERE id = $2")
                .bind(new_name)
                .bind(folder_id as i32)
                .execute(p)
                .await?;
        }
    }
    folder.name = new_name.to_string();

    if family.storage_provider.as_deref() == Some("google") {
        let mappings = parse_account_folder_ids(folder.account_folder_ids_raw.as_deref());
        let mut renamed = false;
        for (acct_id_s, cfid) in mappings {
            if let Ok(aid) = acct_id_s.parse::<i64>() {
                if let Ok(Some(acct)) = get_storage_account(&state.db, aid).await {
                    let mut cfg = state.storage.decrypt_account_config(&acct);
                    if state
                        .storage
                        .google
                        .rename_file(&mut cfg, &cfid, new_name, Some(&state.db), &state.fernet)
                        .await
                        .is_ok()
                    {
                        renamed = true;
                    }
                }
            }
        }
        if !renamed {
            if let Some(ref gfid) = folder.google_drive_folder_id {
                let mut gcfg = state.storage.decrypt_family_config(&family);
                let _ = state
                    .storage
                    .google
                    .rename_file(&mut gcfg, gfid, new_name, Some(&state.db), &state.fernet)
                    .await;
            }
        }
    }

    log_action(
        &state.db,
        "RENAME_FOLDER",
        Some(user.id),
        Some(family_id),
        &ip,
        Some(&format!("Renamed folder '{old_name}' to '{new_name}'")),
    )
    .await;
    state.caches.invalidate_family(family_id);

    let (cnt, total, last_mod) = folder_stats(&state.db, folder.id, folder.created_at).await?;
    Ok(Json(serialize_folder_value(&folder, cnt, total, last_mod)))
}

pub fn soft_delete_folder_recursive<'a>(
    pool: &'a DbPool,
    folder_id: i64,
    batch_id: &'a str,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), sqlx::Error>> + Send + 'a>> {
    Box::pin(async move {
        let subfolders: Vec<i64> = match pool {
            DbPool::Sqlite(p) => {
                sqlx::query_scalar(
                    "SELECT id FROM folders WHERE parent_id = ? AND deleted_at IS NULL",
                )
                .bind(folder_id)
                .fetch_all(p)
                .await?
            }
            DbPool::Postgres(p) => {
                sqlx::query_scalar(
                    "SELECT CAST(id AS BIGINT) FROM folders WHERE parent_id = $1 AND deleted_at IS NULL",
                )
                .bind(folder_id as i32)
                .fetch_all(p)
                .await?
            }
        };

        for sub_id in subfolders {
            soft_delete_folder_recursive(pool, sub_id, batch_id).await?;
        }

        let now = Utc::now();
        match pool {
            DbPool::Sqlite(p) => {
                sqlx::query(
                    "UPDATE files SET deleted_at = ?, deletion_batch_id = ? WHERE folder_id = ? AND deleted_at IS NULL",
                )
                .bind(now)
                .bind(batch_id)
                .bind(folder_id)
                .execute(p)
                .await?;
                sqlx::query(
                    "UPDATE folders SET deleted_at = ?, deletion_batch_id = ? WHERE id = ?",
                )
                .bind(now)
                .bind(batch_id)
                .bind(folder_id)
                .execute(p)
                .await?;
            }
            DbPool::Postgres(p) => {
                sqlx::query(
                    "UPDATE files SET deleted_at = $1, deletion_batch_id = $2 WHERE folder_id = $3 AND deleted_at IS NULL",
                )
                .bind(now)
                .bind(batch_id)
                .bind(folder_id as i32)
                .execute(p)
                .await?;
                sqlx::query(
                    "UPDATE folders SET deleted_at = $1, deletion_batch_id = $2 WHERE id = $3",
                )
                .bind(now)
                .bind(batch_id)
                .bind(folder_id as i32)
                .execute(p)
                .await?;
            }
        }
        Ok(())
    })
}

pub async fn delete_folder(
    State(state): State<AppState>,
    headers: HeaderMap,
    ClientIp(ip): ClientIp,
    Path(folder_id): Path<i64>,
) -> AppResult<StatusCode> {
    let user = require_session(&state, &headers).await?;
    let family_id = user
        .family_id
        .as_deref()
        .ok_or_else(|| AppError::not_found("Folder not found"))?;
    let folder = get_folder_for_family(&state.db, folder_id, family_id, false)
        .await?
        .ok_or_else(|| AppError::not_found("Folder not found"))?;

    let batch_id = uuid::Uuid::new_v4().to_string();
    soft_delete_folder_recursive(&state.db, folder_id, &batch_id).await?;

    log_action(
        &state.db,
        "DELETE_FOLDER",
        Some(user.id),
        Some(family_id),
        &ip,
        Some(&format!("Soft-deleted folder: {}", folder.name)),
    )
    .await;
    state.caches.invalidate_family(family_id);

    Ok(StatusCode::NO_CONTENT)
}

pub async fn move_folder(
    State(state): State<AppState>,
    headers: HeaderMap,
    ClientIp(ip): ClientIp,
    Path(folder_id): Path<i64>,
    Json(body): Json<FolderMove>,
) -> AppResult<Json<Value>> {
    let user = require_session(&state, &headers).await?;
    let family_id = user
        .family_id
        .as_deref()
        .ok_or_else(|| AppError::not_found("Folder not found"))?;
    let mut folder = get_folder_for_family(&state.db, folder_id, family_id, false)
        .await?
        .ok_or_else(|| AppError::not_found("Folder not found"))?;

    if let Some(dest_pid) = body.parent_id {
        if dest_pid == folder_id {
            return Err(AppError::bad_request("Cannot move a folder inside itself"));
        }
        let mut cursor = get_folder_for_family(&state.db, dest_pid, family_id, false)
            .await?
            .ok_or_else(|| AppError::not_found("Folder not found"))?;

        // Ancestor cycle detection
        let mut depth = 0;
        loop {
            if cursor.id == folder_id {
                return Err(AppError::bad_request(
                    "Cannot move a folder inside its own subfolder",
                ));
            }
            depth += 1;
            if depth > 1000 {
                return Err(AppError::bad_request("Folder hierarchy cycle detected"));
            }
            let Some(next_pid) = cursor.parent_id else {
                break;
            };
            let Some(next) = get_folder_for_family(&state.db, next_pid, family_id, false).await?
            else {
                break;
            };
            cursor = next;
        }
    }

    let family = get_family_by_id(&state.db, family_id)
        .await?
        .ok_or_else(|| AppError::not_found("Family record not found"))?;

    if family.storage_provider.as_deref() == Some("google") {
        let mappings = parse_account_folder_ids(folder.account_folder_ids_raw.as_deref());
        let mut moved = false;
        for (acct_id_s, cfid) in mappings {
            if let Ok(aid) = acct_id_s.parse::<i64>() {
                if let Ok(Some(acct)) = get_storage_account(&state.db, aid).await {
                    if let Ok(dest_cid) = state
                        .storage
                        .ensure_folder_for_account(&state.db, body.parent_id, &acct, &family)
                        .await
                    {
                        let mut cfg = state.storage.decrypt_account_config(&acct);
                        if state
                            .storage
                            .google
                            .move_file(&mut cfg, &cfid, &dest_cid, Some(&state.db), &state.fernet)
                            .await
                            .is_ok()
                        {
                            moved = true;
                        }
                    }
                }
            }
        }
        if !moved {
            if let Some(ref gfid) = folder.google_drive_folder_id {
                if let Ok(dest_cid) =
                    ensure_google_folder_cloud_id(&state, &family, body.parent_id).await
                {
                    let mut gcfg = state.storage.decrypt_family_config(&family);
                    let _ = state
                        .storage
                        .google
                        .move_file(&mut gcfg, gfid, &dest_cid, Some(&state.db), &state.fernet)
                        .await;
                }
            }
        }
    }

    match &state.db {
        DbPool::Sqlite(p) => {
            sqlx::query("UPDATE folders SET parent_id = ? WHERE id = ?")
                .bind(body.parent_id)
                .bind(folder_id)
                .execute(p)
                .await?;
        }
        DbPool::Postgres(p) => {
            sqlx::query("UPDATE folders SET parent_id = $1 WHERE id = $2")
                .bind(body.parent_id.map(|v| v as i32))
                .bind(folder_id as i32)
                .execute(p)
                .await?;
        }
    }
    folder.parent_id = body.parent_id;

    let dest = match folder.parent_id {
        None => "Root".to_string(),
        Some(id) => format!("Folder ID {id}"),
    };
    log_action(
        &state.db,
        "MOVE_FOLDER",
        Some(user.id),
        Some(family_id),
        &ip,
        Some(&format!("Moved folder '{}' to '{dest}'", folder.name)),
    )
    .await;
    state.caches.invalidate_family(family_id);

    let (cnt, total, last_mod) = folder_stats(&state.db, folder.id, folder.created_at).await?;
    Ok(Json(serialize_folder_value(&folder, cnt, total, last_mod)))
}

pub fn ensure_google_folder_cloud_id<'a>(
    state: &'a AppState,
    family: &'a FamilyRow,
    folder_id: Option<i64>,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<String, AppError>> + Send + 'a>> {
    Box::pin(async move {
        let Some(fid) = folder_id else {
            return Ok(family
                .vault_folder_id
                .clone()
                .unwrap_or_else(|| "root".to_string()));
        };
        let folder = get_folder_for_family(&state.db, fid, &family.id, true)
            .await?
            .ok_or_else(|| AppError::not_found("Folder not found"))?;
        if let Some(ref gfid) = folder.google_drive_folder_id {
            if !gfid.is_empty() {
                return Ok(gfid.clone());
            }
        }
        let parent_cloud_id =
            ensure_google_folder_cloud_id(state, family, folder.parent_id).await?;
        let mut gcfg = state.storage.decrypt_family_config(family);
        let new_cid = state
            .storage
            .google
            .create_folder(
                &mut gcfg,
                &parent_cloud_id,
                &folder.name,
                Some(&state.db),
                &state.fernet,
            )
            .await?;

        match &state.db {
            DbPool::Sqlite(p) => {
                let _ = sqlx::query(
                    "UPDATE folders SET google_drive_folder_id = ?, cloud_folder_id = ? WHERE id = ?",
                )
                .bind(&new_cid)
                .bind(&new_cid)
                .bind(fid)
                .execute(p)
                .await;
            }
            DbPool::Postgres(p) => {
                let _ = sqlx::query(
                    "UPDATE folders SET google_drive_folder_id = $1, cloud_folder_id = $1 WHERE id = $2",
                )
                .bind(&new_cid)
                .bind(fid as i32)
                .execute(p)
                .await;
            }
        }
        Ok(new_cid)
    })
}

use crate::crypto::create_file_access_token_scoped;
use crate::db::models::FileRow;
use crate::db::repo::{
    family_used_bytes, get_family_by_id, get_file_for_family, get_folder_for_family,
    get_shared_file_ids, get_storage_account, list_storage_accounts, map_file_pg, map_file_sq,
    serialize_file_value,
};
use crate::db::DbPool;
use crate::error::{AppError, AppResult};
use crate::middleware::auth::{require_session, require_session_or_preview};
use crate::middleware::client_ip::ClientIp;
use crate::routes::folders::ensure_google_folder_cloud_id;
use crate::services::audit::log_action;
use crate::services::mime::{
    is_allowed_extension, is_safe_filename, is_svg_file, resolve_download_filename_and_type,
    sanitize_header_filename, split_extension, validate_file_content_signature,
};
use crate::services::thumbnail::generate_thumbnail_jpeg;
use crate::services::virus_scan::scan_sha256_for_viruses;
use crate::state::AppState;
use crate::storage::StorageManager;
use axum::body::Body;
use axum::extract::{Multipart, Path, Query, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::Response;
use axum::Json;
use chrono::Utc;
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::io::Write;

#[derive(Debug, Deserialize)]
pub struct ListFilesQuery {
    pub folder_id: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct PreviewQuery {
    pub thumbnail: Option<bool>,
    pub token: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct DownloadQuery {
    pub token: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct FileRename {
    pub filename: String,
}

#[derive(Debug, Deserialize)]
pub struct FileMove {
    pub folder_id: Option<i64>,
}

#[derive(Debug, Deserialize)]
pub struct PresignedUploadRequest {
    pub filename: String,
    pub file_type: String,
    pub size_bytes: i64,
    pub folder_id: Option<i64>,
}

#[derive(Debug, Deserialize)]
pub struct PresignedUploadComplete {
    pub cloud_file_id: String,
    pub filename: String,
    pub file_type: String,
    pub size_bytes: i64,
    pub folder_id: Option<i64>,
}

/// Mint fresh per-caller `preview_token` on cached file JSON entries
/// (fixes Python's cross-user preview_token leak in shared family caches).
pub fn attach_preview_tokens(state: &AppState, raw_items: &Value, user_id: i64) -> Value {
    let Some(arr) = raw_items.as_array() else {
        return raw_items.clone();
    };
    let out: Vec<Value> = arr
        .iter()
        .map(|item| {
            let mut obj = item.clone();
            if let Some(fid) = obj.get("id").and_then(|v| v.as_i64()) {
                let fam_id = obj.get("family_id").and_then(|v| v.as_str());
                let tok = create_file_access_token_scoped(
                    &state.config.jwt_secret,
                    &state.config.jwt_algorithm,
                    fid,
                    user_id,
                    fam_id,
                )
                .ok();
                if let Some(m) = obj.as_object_mut() {
                    m.insert("preview_token".to_string(), json!(tok));
                }
            }
            obj
        })
        .collect();
    Value::Array(out)
}

pub async fn get_files(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<ListFilesQuery>,
) -> AppResult<Json<Value>> {
    let user = require_session(&state, &headers).await?;
    let Some(family_id) = user.family_id.as_deref() else {
        return Err(AppError::bad_request("User has not joined a family yet."));
    };

    let norm_folder = match q.folder_id.as_deref() {
        None => "all".to_string(),
        Some("") | Some("root") => "root".to_string(),
        Some(s) => s.to_string(),
    };

    let cache_key = format!("files:{family_id}:{norm_folder}");
    if let Some(cached) = state.caches.folder_listing.get(&cache_key) {
        return Ok(Json(attach_preview_tokens(&state, &cached, user.id)));
    }

    let filter_folder_id: Option<Option<i64>> = match q.folder_id.as_deref() {
        None => None,
        Some("") | Some("root") => Some(None),
        Some(s) => {
            let fid = s
                .parse::<i64>()
                .map_err(|_| AppError::bad_request("Invalid folder_id format"))?;
            if get_folder_for_family(&state.db, fid, family_id, false)
                .await?
                .is_none()
            {
                return Err(AppError::not_found("Folder not found"));
            }
            Some(Some(fid))
        }
    };

    let files: Vec<FileRow> = match (&state.db, filter_folder_id) {
        (DbPool::Sqlite(p), None) => sqlx::query(
            "SELECT f.*, u.email AS uploader_email FROM files f LEFT JOIN users u ON u.id = f.uploader_id
             WHERE f.family_id = ? AND f.deleted_at IS NULL",
        )
        .bind(family_id)
        .fetch_all(p)
        .await?
        .iter()
        .map(map_file_sq)
        .collect(),
        (DbPool::Sqlite(p), Some(None)) => sqlx::query(
            "SELECT f.*, u.email AS uploader_email FROM files f LEFT JOIN users u ON u.id = f.uploader_id
             WHERE f.family_id = ? AND f.folder_id IS NULL AND f.deleted_at IS NULL",
        )
        .bind(family_id)
        .fetch_all(p)
        .await?
        .iter()
        .map(map_file_sq)
        .collect(),
        (DbPool::Sqlite(p), Some(Some(fid))) => sqlx::query(
            "SELECT f.*, u.email AS uploader_email FROM files f LEFT JOIN users u ON u.id = f.uploader_id
             WHERE f.family_id = ? AND f.folder_id = ? AND f.deleted_at IS NULL",
        )
        .bind(family_id)
        .bind(fid)
        .fetch_all(p)
        .await?
        .iter()
        .map(map_file_sq)
        .collect(),
        (DbPool::Postgres(p), None) => sqlx::query(
            "SELECT f.*, u.email AS uploader_email FROM files f LEFT JOIN users u ON u.id = f.uploader_id
             WHERE f.family_id = $1 AND f.deleted_at IS NULL",
        )
        .bind(family_id)
        .fetch_all(p)
        .await?
        .iter()
        .map(map_file_pg)
        .collect(),
        (DbPool::Postgres(p), Some(None)) => sqlx::query(
            "SELECT f.*, u.email AS uploader_email FROM files f LEFT JOIN users u ON u.id = f.uploader_id
             WHERE f.family_id = $1 AND f.folder_id IS NULL AND f.deleted_at IS NULL",
        )
        .bind(family_id)
        .fetch_all(p)
        .await?
        .iter()
        .map(map_file_pg)
        .collect(),
        (DbPool::Postgres(p), Some(Some(fid))) => sqlx::query(
            "SELECT f.*, u.email AS uploader_email FROM files f LEFT JOIN users u ON u.id = f.uploader_id
             WHERE f.family_id = $1 AND f.folder_id = $2 AND f.deleted_at IS NULL",
        )
        .bind(family_id)
        .bind(fid as i32)
        .fetch_all(p)
        .await?
        .iter()
        .map(map_file_pg)
        .collect(),
    };

    let shared_ids = get_shared_file_ids(&state.db, family_id).await?;
    let raw_list = Value::Array(
        files
            .iter()
            .map(|f| serialize_file_value(f, shared_ids.contains(&f.id), None))
            .collect(),
    );

    state.caches.folder_listing.set(cache_key, raw_list.clone());
    Ok(Json(attach_preview_tokens(&state, &raw_list, user.id)))
}

/// Bounded-memory streaming multipart upload:
/// streams chunks directly to a `tempfile` spool while checking size cap, magic bytes, and SHA-256.
pub async fn upload_file(
    State(state): State<AppState>,
    headers: HeaderMap,
    ClientIp(ip): ClientIp,
    mut multipart: Multipart,
) -> AppResult<(StatusCode, Json<Value>)> {
    let user = require_session(&state, &headers).await?;
    let family_id = user
        .family_id
        .as_deref()
        .ok_or_else(|| AppError::not_found("Family record not found"))?;
    let mut family = get_family_by_id(&state.db, family_id)
        .await?
        .ok_or_else(|| AppError::not_found("Family record not found"))?;

    let max_bytes = (state.config.max_file_size_mb as u64) * 1024 * 1024;
    if let Some(cl) = headers
        .get(header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse::<u64>().ok())
    {
        if cl > max_bytes + 1024 * 1024 {
            return Err(AppError::bad_request(format!(
                "File size exceeds the maximum limit of {}MB.",
                state.config.max_file_size_mb
            )));
        }
    }

    let mut folder_id: Option<i64> = None;
    let mut filename: Option<String> = None;
    let mut content_type: Option<String> = None;
    let mut spool: Option<tempfile::NamedTempFile> = None;
    let mut file_size: u64 = 0;
    let mut sha256_hex = String::new();
    let mut first_8k: Vec<u8> = Vec::with_capacity(8192);

    while let Some(mut field) = multipart
        .next_field()
        .await
        .map_err(|e| AppError::bad_request(format!("Invalid multipart payload: {e}")))?
    {
        let field_name = field.name().unwrap_or("").to_string();
        if field_name == "folder_id" {
            let txt = field
                .text()
                .await
                .map_err(|_| AppError::bad_request("Invalid folder_id"))?;
            let trimmed = txt.trim();
            if !trimmed.is_empty() && trimmed != "null" {
                folder_id = Some(
                    trimmed
                        .parse::<i64>()
                        .map_err(|_| AppError::bad_request("Invalid folder_id format"))?,
                );
            }
        } else if field_name == "file" {
            let fname = field
                .file_name()
                .map(|s| s.to_string())
                .ok_or_else(|| AppError::bad_request("Filename is required."))?;
            let ctype = field.content_type().map(|s| s.to_string());

            if !is_safe_filename(&fname) {
                return Err(AppError::bad_request(
                    "Filename contains unsupported characters. Use only letters, numbers, spaces, and ._-()[].",
                ));
            }
            let (_, ext) = split_extension(&fname);
            let guessed = mime_guess::from_path(&fname).first_raw().unwrap_or("");
            let is_video_mime = ctype
                .as_deref()
                .is_some_and(|m| m.to_ascii_lowercase().starts_with("video/"))
                || guessed.to_ascii_lowercase().starts_with("video/");
            if !is_allowed_extension(&ext) && !is_video_mime {
                return Err(AppError::bad_request(
                    "File type not allowed. Supported formats: PDF, Word, Excel, Images, Videos, and TXT.",
                ));
            }

            let mut tmp = tempfile::NamedTempFile::new()
                .map_err(|e| AppError::internal(format!("Spool file error: {e}")))?;
            let mut hasher = Sha256::new();
            let mut total: u64 = 0;

            while let Some(chunk) = field
                .chunk()
                .await
                .map_err(|e| AppError::bad_request(format!("Upload stream error: {e}")))?
            {
                total += chunk.len() as u64;
                if total > max_bytes {
                    return Err(AppError::bad_request(format!(
                        "File size exceeds the maximum limit of {}MB.",
                        state.config.max_file_size_mb
                    )));
                }
                if first_8k.len() < 8192 {
                    let take = (8192 - first_8k.len()).min(chunk.len());
                    first_8k.extend_from_slice(&chunk[..take]);
                }
                hasher.update(&chunk);
                tmp.write_all(&chunk)
                    .map_err(|e| AppError::internal(format!("Spool write error: {e}")))?;
            }
            tmp.flush()
                .map_err(|e| AppError::internal(format!("Spool flush error: {e}")))?;

            if total == 0 {
                return Err(AppError::bad_request("Uploaded file is empty."));
            }
            if !validate_file_content_signature(&first_8k, &ext) {
                return Err(AppError::bad_request(
                    "File content does not match the file extension signature.",
                ));
            }

            filename = Some(fname);
            content_type = ctype;
            spool = Some(tmp);
            file_size = total;
            sha256_hex = hex::encode(hasher.finalize());
        }
    }

    let fname = filename.ok_or_else(|| AppError::bad_request("No file field provided."))?;
    let tmp = spool.ok_or_else(|| AppError::bad_request("Uploaded file is empty."))?;

    if let Some(fid) = folder_id {
        if get_folder_for_family(&state.db, fid, family_id, false)
            .await?
            .is_none()
        {
            return Err(AppError::not_found("Folder not found"));
        }
    }

    if file_name_exists(&state.db, family_id, folder_id, &fname, None).await? {
        return Err(AppError::bad_request(
            "A file with this name already exists in this folder.",
        ));
    }

    // Check family available storage quota BEFORE cloud upload / VirusTotal scan
    let active_accts = list_storage_accounts(&state.db, family_id, true).await?;
    let summary =
        crate::db::repo::compute_family_storage_summary(&state.db, &family, &active_accts).await?;
    if !summary.has_unlimited_account
        && summary.effective_capacity_bytes > 0
        && summary.famdoc_used_bytes + (file_size as i64) > summary.effective_capacity_bytes
    {
        if summary.uses_pooled_drives {
            return Err(AppError::bad_request(format!(
                "Not enough available Google Drive space. {} available across your connected drives (file is {}).",
                format_bytes(summary.available_bytes),
                format_bytes(file_size as i64)
            )));
        }
        return Err(AppError::bad_request(format!(
            "Storage quota exceeded. Your family is allowed up to {} of total vault storage.",
            format_bytes(summary.effective_capacity_bytes)
        )));
    }

    // VirusTotal SHA-256 check (creates lightweight copy path only if VT key is configured)
    let vt_spool = if !state.config.virustotal_api_key.is_empty() {
        let vt_copy = tmp.path().with_extension("vt");
        let _ = std::fs::copy(tmp.path(), &vt_copy);
        Some(vt_copy)
    } else {
        None
    };
    if !scan_sha256_for_viruses(
        &state.http_client,
        &state.config.virustotal_api_key,
        &sha256_hex,
        &fname,
        vt_spool,
    )
    .await
    {
        return Err(AppError::bad_request(
            "Security error: Upload blocked. The file matches a known malware signature.",
        ));
    }

    let resolved_mime = match content_type.as_deref() {
        Some(ct) if !ct.is_empty() && ct != "application/octet-stream" => ct.to_string(),
        _ => mime_guess::from_path(&fname)
            .first_raw()
            .unwrap_or("application/octet-stream")
            .to_string(),
    };

    state
        .storage
        .initialize_family_storage(&state.db, &mut family)
        .await?;
    let provider = family
        .storage_provider
        .as_deref()
        .unwrap_or("local")
        .to_string();

    let mut upload_success = false;
    let mut cloud_id: Option<String> = None;
    let mut cloud_link: Option<String> = None;
    let mut selected_acct_id: Option<i64> = None;

    if provider == "google" {
        let selected = state
            .storage
            .select_target_account(&state.db, &family, file_size as i64)
            .await;
        if selected.is_none() {
            let active = list_storage_accounts(&state.db, family_id, true).await?;
            if !active.is_empty() {
                let mut max_free = 0i64;
                for mut a in active {
                    if let Some(free) = state
                        .storage
                        .get_or_refresh_free_space(&state.db, &mut a)
                        .await
                    {
                        if free > max_free {
                            max_free = free;
                        }
                    }
                }
                return Err(AppError::bad_request(format!(
                    "File '{}' ({}) cannot be uploaded. No single Google Drive account has sufficient free space (largest available space on a single drive is {}). Google Drive does not allow splitting a single file across multiple accounts.",
                    fname,
                    format_bytes(file_size as i64),
                    format_bytes(max_free)
                )));
            }
        }

        if let Some(acct) = selected {
            selected_acct_id = Some(acct.id);
            let mut tcfg = state.storage.decrypt_account_config(&acct);
            if let Ok(target_vault_id) = state
                .storage
                .ensure_folder_for_account(&state.db, folder_id, &acct, &family)
                .await
            {
                if let Ok(bytes) = tokio::fs::read(tmp.path()).await {
                    match state
                        .storage
                        .google
                        .upload_file_bytes(
                            &mut tcfg,
                            &target_vault_id,
                            &fname,
                            bytes,
                            &resolved_mime,
                            Some(&state.db),
                            &state.fernet,
                        )
                        .await
                    {
                        Ok(res) => {
                            cloud_id = Some(res.cloud_file_id);
                            cloud_link = res.cloud_link;
                            upload_success = true;
                        }
                        Err(e) => {
                            tracing::warn!(
                                "Direct Google Drive upload failed: {e}. Falling back to local storage and background sync."
                            );
                        }
                    }
                }
            }
        }
    }

    let now = Utc::now();
    let db_file = if let (true, Some(cid)) = (upload_success, cloud_id) {
        if let Some(aid) = selected_acct_id {
            match &state.db {
                DbPool::Sqlite(p) => {
                    let _ = sqlx::query(
                        "UPDATE storage_accounts SET cached_quota_used = COALESCE(cached_quota_used, 0) + ? WHERE id = ?",
                    )
                    .bind(file_size as i64)
                    .bind(aid)
                    .execute(p)
                    .await;
                }
                DbPool::Postgres(p) => {
                    let _ = sqlx::query(
                        "UPDATE storage_accounts SET cached_quota_used = COALESCE(cached_quota_used, 0) + $1 WHERE id = $2",
                    )
                    .bind(file_size as i64)
                    .bind(aid as i32)
                    .execute(p)
                    .await;
                }
            }
        }
        insert_file_record(
            &state.db,
            &fname,
            &resolved_mime,
            file_size as i64,
            user.id,
            folder_id,
            family_id,
            &provider,
            None,
            Some(&cid),
            Some(&cid),
            cloud_link.as_deref(),
            false,
            None,
            Some(&provider),
            &provider,
            selected_acct_id,
            now,
            &user.email,
        )
        .await?
    } else {
        let local_id = state
            .storage
            .local
            .write_from_spool(family_id, &fname, tmp.path())
            .await?;
        let pending = provider != "local";
        insert_file_record(
            &state.db,
            &fname,
            &resolved_mime,
            file_size as i64,
            user.id,
            folder_id,
            family_id,
            "local",
            Some(&local_id),
            None,
            None,
            None,
            pending,
            pending.then_some(now),
            None,
            &provider,
            selected_acct_id,
            now,
            &user.email,
        )
        .await?
    };

    log_action(
        &state.db,
        "UPLOAD_FILE",
        Some(user.id),
        Some(family_id),
        &ip,
        Some(&format!(
            "Uploaded file: {} ({} bytes)",
            db_file.filename, db_file.size_bytes
        )),
    )
    .await;
    state.caches.invalidate_family(family_id);

    let tok = create_file_access_token_scoped(
        &state.config.jwt_secret,
        &state.config.jwt_algorithm,
        db_file.id,
        user.id,
        Some(family_id),
    )
    .ok();
    Ok((
        StatusCode::CREATED,
        Json(serialize_file_value(&db_file, false, tok)),
    ))
}

pub async fn get_upload_url(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<PresignedUploadRequest>,
) -> AppResult<Json<Value>> {
    let user = require_session(&state, &headers).await?;
    let family_id = user
        .family_id
        .as_deref()
        .ok_or_else(|| AppError::not_found("Family record not found"))?;
    let family = get_family_by_id(&state.db, family_id)
        .await?
        .ok_or_else(|| AppError::not_found("Family record not found"))?;

    if req.size_bytes < 1 {
        return Err(AppError::UnprocessableEntity(
            "size_bytes must be >= 1".to_string(),
        ));
    }
    if let Some(fid) = req.folder_id {
        if get_folder_for_family(&state.db, fid, family_id, false)
            .await?
            .is_none()
        {
            return Err(AppError::not_found("Folder not found"));
        }
    }
    if !is_safe_filename(&req.filename) {
        return Err(AppError::bad_request(
            "Filename contains unsupported characters.",
        ));
    }
    let (_, ext) = split_extension(&req.filename);
    let guessed = mime_guess::from_path(&req.filename)
        .first_raw()
        .unwrap_or("");
    let is_video = req.file_type.to_ascii_lowercase().starts_with("video/")
        || guessed.to_ascii_lowercase().starts_with("video/");
    if !is_allowed_extension(&ext) && !is_video {
        return Err(AppError::bad_request("File type not allowed."));
    }
    let max_bytes = (state.config.max_file_size_mb as i64) * 1024 * 1024;
    if req.size_bytes > max_bytes {
        return Err(AppError::bad_request(format!(
            "File size exceeds maximum limit of {}MB.",
            state.config.max_file_size_mb
        )));
    }
    if file_name_exists(&state.db, family_id, req.folder_id, &req.filename, None).await? {
        return Err(AppError::bad_request(
            "A file with this name already exists in this folder.",
        ));
    }
    let used = family_used_bytes(&state.db, family_id).await?;
    if family.storage_quota_bytes > 0 && used + req.size_bytes > family.storage_quota_bytes {
        return Err(AppError::bad_request("Family storage quota exceeded."));
    }

    let Some(creds) = state.storage.r2_credentials(None) else {
        return Err(AppError::service_unavailable(
            "Direct Cloudflare R2 upload is not configured on this environment. Use standard /upload endpoint.",
        ));
    };

    let presigned = state.storage.r2.generate_presigned_upload_url(
        &creds,
        family_id,
        &req.filename,
        &req.file_type,
        3600,
    )?;

    Ok(Json(json!({
        "upload_url": presigned.upload_url,
        "cloud_file_id": presigned.object_key,
        "bucket": presigned.bucket,
        "expires_in": presigned.expires_in,
    })))
}

pub async fn complete_direct_upload(
    State(state): State<AppState>,
    headers: HeaderMap,
    ClientIp(ip): ClientIp,
    Json(req): Json<PresignedUploadComplete>,
) -> AppResult<(StatusCode, Json<Value>)> {
    let user = require_session(&state, &headers).await?;
    let family_id = user
        .family_id
        .as_deref()
        .ok_or_else(|| AppError::not_found("Family record not found"))?;
    let family = get_family_by_id(&state.db, family_id)
        .await?
        .ok_or_else(|| AppError::not_found("Family record not found"))?;

    if let Some(fid) = req.folder_id {
        if get_folder_for_family(&state.db, fid, family_id, false)
            .await?
            .is_none()
        {
            return Err(AppError::not_found("Folder not found"));
        }
    }
    if file_name_exists(&state.db, family_id, req.folder_id, &req.filename, None).await? {
        return Err(AppError::bad_request(
            "A file with this name already exists in this folder.",
        ));
    }

    let now = Utc::now();
    let pending = family.storage_provider.as_deref() == Some("google");
    let db_file = insert_file_record(
        &state.db,
        &req.filename,
        &req.file_type,
        req.size_bytes,
        user.id,
        req.folder_id,
        family_id,
        "r2",
        None,
        Some(&req.cloud_file_id),
        None,
        None,
        pending,
        pending.then_some(now),
        None,
        "r2",
        None,
        now,
        &user.email,
    )
    .await?;

    log_action(
        &state.db,
        "UPLOAD_FILE",
        Some(user.id),
        Some(family_id),
        &ip,
        Some(&format!(
            "Direct uploaded file: {} ({} bytes)",
            db_file.filename, db_file.size_bytes
        )),
    )
    .await;
    state.caches.invalidate_family(family_id);

    let tok = create_file_access_token_scoped(
        &state.config.jwt_secret,
        &state.config.jwt_algorithm,
        db_file.id,
        user.id,
        Some(family_id),
    )
    .ok();
    Ok((
        StatusCode::CREATED,
        Json(serialize_file_value(&db_file, false, tok)),
    ))
}

pub async fn get_preview_token(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(file_id): Path<i64>,
) -> AppResult<Json<Value>> {
    let user = require_session(&state, &headers).await?;
    let family_id = user
        .family_id
        .as_deref()
        .ok_or_else(|| AppError::not_found("File not found"))?;
    let file = get_file_for_family(&state.db, file_id, family_id, false)
        .await?
        .ok_or_else(|| AppError::not_found("File not found"))?;

    let token = create_file_access_token_scoped(
        &state.config.jwt_secret,
        &state.config.jwt_algorithm,
        file.id,
        user.id,
        Some(family_id),
    )
    .map_err(AppError::internal)?;
    Ok(Json(json!({ "token": token })))
}

pub async fn download_file(
    State(state): State<AppState>,
    headers: HeaderMap,
    ClientIp(ip): ClientIp,
    Path(file_id): Path<i64>,
    Query(q): Query<DownloadQuery>,
) -> AppResult<Response> {
    let user = require_session_or_preview(&state, &headers, q.token.as_deref(), file_id).await?;
    let family_id = user
        .family_id
        .as_deref()
        .ok_or_else(|| AppError::not_found("File not found"))?;
    let file = get_file_for_family(&state.db, file_id, family_id, false)
        .await?
        .ok_or_else(|| AppError::not_found("File not found"))?;

    log_action(
        &state.db,
        "DOWNLOAD_FILE",
        Some(user.id),
        Some(family_id),
        &ip,
        Some(&format!("Downloaded file: {}", file.filename)),
    )
    .await;

    stream_file_response(&state, &file, None, true).await
}

pub async fn preview_file(
    State(state): State<AppState>,
    headers: HeaderMap,
    ClientIp(ip): ClientIp,
    Path(file_id): Path<i64>,
    Query(q): Query<PreviewQuery>,
) -> AppResult<Response> {
    let user = require_session_or_preview(&state, &headers, q.token.as_deref(), file_id).await?;
    let family_id = user
        .family_id
        .as_deref()
        .ok_or_else(|| AppError::not_found("File not found"))?;
    let file = get_file_for_family(&state.db, file_id, family_id, false)
        .await?
        .ok_or_else(|| AppError::not_found("File not found"))?;

    log_action(
        &state.db,
        "PREVIEW_FILE",
        Some(user.id),
        Some(family_id),
        &ip,
        Some(&format!("Previewed file: {}", file.filename)),
    )
    .await;

    if q.thumbnail.unwrap_or(false) {
        if file.storage_provider == "google" {
            if let (Some(gfid), Some(mut cfg)) = (
                file.google_drive_file_id
                    .as_deref()
                    .or(file.cloud_file_id.as_deref()),
                state
                    .storage
                    .resolve_file_account_config(&state.db, &file)
                    .await,
            ) {
                if let Some(stream) = state
                    .storage
                    .google
                    .stream_thumbnail(&mut cfg, gfid, Some(&state.db), &state.fernet)
                    .await
                {
                    let safe = sanitize_header_filename(&file.filename);
                    let mut resp = Response::new(Body::from_stream(stream));
                    let h = resp.headers_mut();
                    h.insert(header::CONTENT_TYPE, HeaderValue::from_static("image/jpeg"));
                    h.insert(
                        header::CONTENT_DISPOSITION,
                        HeaderValue::from_str(&format!("inline; filename=\"thumb_{safe}.jpg\""))
                            .unwrap_or_else(|_| HeaderValue::from_static("inline")),
                    );
                    h.insert(
                        header::CACHE_CONTROL,
                        HeaderValue::from_static("public, max-age=604800"),
                    );
                    return Ok(resp);
                }
            }
        }

        let ft_lower = file.file_type.to_ascii_lowercase();
        if ft_lower == "application/pdf" || ft_lower.starts_with("video/") {
            return Err(AppError::UnsupportedMediaType(
                "Thumbnail generation not available for this file type. Fallback to default icon."
                    .to_string(),
            ));
        }

        let mut bytes = state.storage.read_file_bytes(&state.db, &file).await?;
        let mut out_mime = file.file_type.clone();
        if ft_lower.starts_with("image/") {
            if let Ok(thumb) = generate_thumbnail_jpeg(&bytes) {
                bytes = thumb;
                out_mime = "image/jpeg".to_string();
            }
        }

        let etag = format!("\"thumb-{}-{}\"", file.id, bytes.len());
        let safe = sanitize_header_filename(&file.filename);
        let mut resp = Response::new(Body::from(bytes));
        let h = resp.headers_mut();
        h.insert(
            header::CONTENT_TYPE,
            HeaderValue::from_str(&out_mime)
                .unwrap_or_else(|_| HeaderValue::from_static("image/jpeg")),
        );
        h.insert(
            header::CONTENT_DISPOSITION,
            HeaderValue::from_str(&format!("inline; filename=\"thumb_{safe}.jpg\""))
                .unwrap_or_else(|_| HeaderValue::from_static("inline")),
        );
        h.insert(
            header::CACHE_CONTROL,
            HeaderValue::from_static("public, max-age=2592000, immutable"),
        );
        h.insert(
            header::ETAG,
            HeaderValue::from_str(&etag).unwrap_or_else(|_| HeaderValue::from_static("\"thumb\"")),
        );
        h.insert(
            header::X_CONTENT_TYPE_OPTIONS,
            HeaderValue::from_static("nosniff"),
        );
        return Ok(resp);
    }

    let range = headers.get(header::RANGE).and_then(|v| v.to_str().ok());
    stream_file_response(&state, &file, range, false).await
}

pub async fn stream_file_response(
    state: &AppState,
    file: &FileRow,
    range_header: Option<&str>,
    as_attachment: bool,
) -> AppResult<Response> {
    let (resolved_name, resolved_mime) =
        resolve_download_filename_and_type(&file.filename, Some(&file.file_type), None);
    let safe_name = sanitize_header_filename(&resolved_name);
    let is_svg = is_svg_file(&file.filename, &resolved_mime);
    let disposition = if as_attachment || is_svg {
        format!("attachment; filename=\"{safe_name}\"")
    } else {
        format!("inline; filename=\"{safe_name}\"")
    };

    let cascade = StorageManager::cascade_order(&file.storage_provider);
    for p_name in cascade {
        match p_name {
            "local" => {
                let fid = file.local_file_id.as_deref().or_else(|| {
                    (file.storage_provider == "local")
                        .then_some(file.legacy_file_id.as_deref())
                        .flatten()
                });
                if let Some(id) = fid {
                    if let Ok((stream, start, end, total)) = state
                        .storage
                        .local
                        .open_stream(&file.family_id, id, range_header)
                        .await
                    {
                        return Ok(build_stream_response(
                            Body::from_stream(stream),
                            &resolved_mime,
                            &disposition,
                            start,
                            end,
                            Some(total),
                            file.size_bytes as u64,
                            is_svg,
                        ));
                    }
                }
            }
            "r2" => {
                let fid = file
                    .cloud_file_id
                    .as_deref()
                    .or(file.local_file_id.as_deref())
                    .or(file.legacy_file_id.as_deref());
                if let (Some(id), Some(creds)) = (fid, state.storage.r2_credentials(None)) {
                    if let Ok((stream, start, end, total)) = state
                        .storage
                        .r2
                        .stream_object(&creds, id, range_header)
                        .await
                    {
                        return Ok(build_stream_response(
                            Body::from_stream(stream),
                            &resolved_mime,
                            &disposition,
                            start,
                            end,
                            total,
                            file.size_bytes as u64,
                            is_svg,
                        ));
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
                if let (Some(id), Some(mut cfg)) = (
                    fid,
                    state
                        .storage
                        .resolve_file_account_config(&state.db, file)
                        .await,
                ) {
                    if let Ok((stream, start, end, total)) = state
                        .storage
                        .google
                        .stream_file(&mut cfg, id, range_header, Some(&state.db), &state.fernet)
                        .await
                    {
                        return Ok(build_stream_response(
                            Body::from_stream(stream),
                            &resolved_mime,
                            &disposition,
                            start,
                            end,
                            total,
                            file.size_bytes as u64,
                            is_svg,
                        ));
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

#[allow(clippy::too_many_arguments)]
fn build_stream_response(
    body: Body,
    mime_type: &str,
    disposition: &str,
    start: Option<u64>,
    end: Option<u64>,
    total: Option<u64>,
    fallback_size: u64,
    is_svg: bool,
) -> Response {
    let mut resp = Response::new(body);
    if start.is_some() && end.is_some() {
        *resp.status_mut() = StatusCode::PARTIAL_CONTENT;
    }
    let h = resp.headers_mut();
    h.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_str(mime_type)
            .unwrap_or_else(|_| HeaderValue::from_static("application/octet-stream")),
    );
    h.insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::from_str(disposition)
            .unwrap_or_else(|_| HeaderValue::from_static("attachment")),
    );
    h.insert(
        header::ACCESS_CONTROL_EXPOSE_HEADERS,
        HeaderValue::from_static("Content-Disposition"),
    );
    h.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    h.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    if is_svg {
        h.insert(
            header::CONTENT_SECURITY_POLICY,
            HeaderValue::from_static("sandbox"),
        );
    }

    if let (Some(s), Some(e)) = (start, end) {
        let tot = total.unwrap_or(fallback_size);
        if let Ok(v) = HeaderValue::from_str(&format!("bytes {s}-{e}/{tot}")) {
            h.insert(header::CONTENT_RANGE, v);
        }
        if let Ok(v) = HeaderValue::from_str(&(e - s + 1).to_string()) {
            h.insert(header::CONTENT_LENGTH, v);
        }
    } else if let Some(tot) = total.or(Some(fallback_size)).filter(|&v| v > 0) {
        if let Ok(v) = HeaderValue::from_str(&tot.to_string()) {
            h.insert(header::CONTENT_LENGTH, v);
        }
    }

    resp
}

pub async fn rename_file(
    State(state): State<AppState>,
    headers: HeaderMap,
    ClientIp(ip): ClientIp,
    Path(file_id): Path<i64>,
    Json(body): Json<FileRename>,
) -> AppResult<Json<Value>> {
    let user = require_session(&state, &headers).await?;
    let family_id = user
        .family_id
        .as_deref()
        .ok_or_else(|| AppError::not_found("File not found"))?;
    let mut file = get_file_for_family(&state.db, file_id, family_id, false)
        .await?
        .ok_or_else(|| AppError::not_found("File not found"))?;

    if user.role != "admin" && file.uploader_id != Some(user.id) {
        return Err(AppError::forbidden(
            "You do not have permission to rename files uploaded by other family members",
        ));
    }

    let old_name = file.filename.clone();
    let new_name = body.filename.trim();
    if !is_safe_filename(new_name) {
        return Err(AppError::bad_request(
            "Filename contains unsupported characters. Use only letters, numbers, spaces, and ._-()[].",
        ));
    }
    if file_name_exists(
        &state.db,
        family_id,
        file.folder_id,
        new_name,
        Some(file.id),
    )
    .await?
    {
        return Err(AppError::bad_request(
            "A file with this name already exists in this folder.",
        ));
    }

    if let Some(ref gfid) = file.google_drive_file_id {
        if let Some(mut cfg) = state
            .storage
            .resolve_file_account_config(&state.db, &file)
            .await
        {
            if let Err(e) = state
                .storage
                .google
                .rename_file(&mut cfg, gfid, new_name, Some(&state.db), &state.fernet)
                .await
            {
                tracing::warn!("Failed to rename file in Google Drive: {e}");
            }
        }
    }

    match &state.db {
        DbPool::Sqlite(p) => {
            sqlx::query("UPDATE files SET filename = ? WHERE id = ?")
                .bind(new_name)
                .bind(file.id)
                .execute(p)
                .await?;
        }
        DbPool::Postgres(p) => {
            sqlx::query("UPDATE files SET filename = $1 WHERE id = $2")
                .bind(new_name)
                .bind(file.id as i32)
                .execute(p)
                .await?;
        }
    }
    file.filename = new_name.to_string();

    log_action(
        &state.db,
        "RENAME_FILE",
        Some(user.id),
        Some(family_id),
        &ip,
        Some(&format!("Renamed file '{old_name}' to '{new_name}'")),
    )
    .await;
    state.caches.invalidate_family(family_id);

    let tok = create_file_access_token_scoped(
        &state.config.jwt_secret,
        &state.config.jwt_algorithm,
        file.id,
        user.id,
        Some(family_id),
    )
    .ok();
    Ok(Json(serialize_file_value(&file, false, tok)))
}

pub async fn delete_file(
    State(state): State<AppState>,
    headers: HeaderMap,
    ClientIp(ip): ClientIp,
    Path(file_id): Path<i64>,
) -> AppResult<StatusCode> {
    let user = require_session(&state, &headers).await?;
    let family_id = user
        .family_id
        .as_deref()
        .ok_or_else(|| AppError::not_found("File not found"))?;
    let file = get_file_for_family(&state.db, file_id, family_id, false)
        .await?
        .ok_or_else(|| AppError::not_found("File not found"))?;

    if user.role != "admin" && file.uploader_id != Some(user.id) {
        return Err(AppError::forbidden(
            "You do not have permission to delete files uploaded by other family members",
        ));
    }

    let now = Utc::now();
    match &state.db {
        DbPool::Sqlite(p) => {
            sqlx::query("UPDATE files SET deleted_at = ?, pending_sync = 0 WHERE id = ?")
                .bind(now)
                .bind(file.id)
                .execute(p)
                .await?;
        }
        DbPool::Postgres(p) => {
            sqlx::query("UPDATE files SET deleted_at = $1, pending_sync = false WHERE id = $2")
                .bind(now)
                .bind(file.id as i32)
                .execute(p)
                .await?;
        }
    }

    log_action(
        &state.db,
        "DELETE_FILE",
        Some(user.id),
        Some(family_id),
        &ip,
        Some(&format!("Deleted file: {}", file.filename)),
    )
    .await;
    state.caches.invalidate_family(family_id);

    Ok(StatusCode::NO_CONTENT)
}

pub async fn move_file(
    State(state): State<AppState>,
    headers: HeaderMap,
    ClientIp(ip): ClientIp,
    Path(file_id): Path<i64>,
    Json(body): Json<FileMove>,
) -> AppResult<Json<Value>> {
    let user = require_session(&state, &headers).await?;
    let family_id = user
        .family_id
        .as_deref()
        .ok_or_else(|| AppError::not_found("File not found"))?;
    let mut file = get_file_for_family(&state.db, file_id, family_id, false)
        .await?
        .ok_or_else(|| AppError::not_found("File not found"))?;

    if let Some(dest_fid) = body.folder_id {
        if get_folder_for_family(&state.db, dest_fid, family_id, false)
            .await?
            .is_none()
        {
            return Err(AppError::not_found("Folder not found"));
        }
    }
    if file_name_exists(
        &state.db,
        family_id,
        body.folder_id,
        &file.filename,
        Some(file.id),
    )
    .await?
    {
        return Err(AppError::bad_request(
            "A file with this name already exists in the destination folder.",
        ));
    }

    let family = get_family_by_id(&state.db, family_id)
        .await?
        .ok_or_else(|| AppError::not_found("Family record not found"))?;

    if family.storage_provider.as_deref() == Some("google") {
        if let Some(ref gfid) = file.google_drive_file_id {
            if let Some(mut cfg) = state
                .storage
                .resolve_file_account_config(&state.db, &file)
                .await
            {
                let dest_cid = if let Some(aid) = file.storage_account_id {
                    if let Ok(Some(acct)) = get_storage_account(&state.db, aid).await {
                        if matches!(acct.status.as_str(), "active" | "disconnecting") {
                            state
                                .storage
                                .ensure_folder_for_account(
                                    &state.db,
                                    body.folder_id,
                                    &acct,
                                    &family,
                                )
                                .await
                                .ok()
                        } else {
                            ensure_google_folder_cloud_id(&state, &family, body.folder_id)
                                .await
                                .ok()
                        }
                    } else {
                        ensure_google_folder_cloud_id(&state, &family, body.folder_id)
                            .await
                            .ok()
                    }
                } else {
                    ensure_google_folder_cloud_id(&state, &family, body.folder_id)
                        .await
                        .ok()
                };
                if let Some(dcid) = dest_cid {
                    if let Err(e) = state
                        .storage
                        .google
                        .move_file(&mut cfg, gfid, &dcid, Some(&state.db), &state.fernet)
                        .await
                    {
                        tracing::warn!("Failed to move file in Google Drive: {e}");
                    }
                }
            }
        }
    }

    match &state.db {
        DbPool::Sqlite(p) => {
            sqlx::query("UPDATE files SET folder_id = ? WHERE id = ?")
                .bind(body.folder_id)
                .bind(file.id)
                .execute(p)
                .await?;
        }
        DbPool::Postgres(p) => {
            sqlx::query("UPDATE files SET folder_id = $1 WHERE id = $2")
                .bind(body.folder_id.map(|v| v as i32))
                .bind(file.id as i32)
                .execute(p)
                .await?;
        }
    }
    file.folder_id = body.folder_id;

    let dest = match file.folder_id {
        None => "Root".to_string(),
        Some(id) => format!("Folder ID {id}"),
    };
    log_action(
        &state.db,
        "MOVE_FILE",
        Some(user.id),
        Some(family_id),
        &ip,
        Some(&format!("Moved file '{}' to '{dest}'", file.filename)),
    )
    .await;
    state.caches.invalidate_family(family_id);

    let tok = create_file_access_token_scoped(
        &state.config.jwt_secret,
        &state.config.jwt_algorithm,
        file.id,
        user.id,
        Some(family_id),
    )
    .ok();
    Ok(Json(serialize_file_value(&file, false, tok)))
}

async fn file_name_exists(
    pool: &DbPool,
    family_id: &str,
    folder_id: Option<i64>,
    filename: &str,
    exclude_id: Option<i64>,
) -> Result<bool, sqlx::Error> {
    let exists = match (pool, folder_id, exclude_id) {
        (DbPool::Sqlite(p), None, None) => {
            sqlx::query("SELECT 1 FROM files WHERE filename = ? AND folder_id IS NULL AND family_id = ? AND deleted_at IS NULL LIMIT 1")
                .bind(filename).bind(family_id).fetch_optional(p).await?.is_some()
        }
        (DbPool::Sqlite(p), Some(fid), None) => {
            sqlx::query("SELECT 1 FROM files WHERE filename = ? AND folder_id = ? AND family_id = ? AND deleted_at IS NULL LIMIT 1")
                .bind(filename).bind(fid).bind(family_id).fetch_optional(p).await?.is_some()
        }
        (DbPool::Sqlite(p), None, Some(eid)) => {
            sqlx::query("SELECT 1 FROM files WHERE filename = ? AND folder_id IS NULL AND family_id = ? AND deleted_at IS NULL AND id != ? LIMIT 1")
                .bind(filename).bind(family_id).bind(eid).fetch_optional(p).await?.is_some()
        }
        (DbPool::Sqlite(p), Some(fid), Some(eid)) => {
            sqlx::query("SELECT 1 FROM files WHERE filename = ? AND folder_id = ? AND family_id = ? AND deleted_at IS NULL AND id != ? LIMIT 1")
                .bind(filename).bind(fid).bind(family_id).bind(eid).fetch_optional(p).await?.is_some()
        }
        (DbPool::Postgres(p), None, None) => {
            sqlx::query("SELECT 1 FROM files WHERE filename = $1 AND folder_id IS NULL AND family_id = $2 AND deleted_at IS NULL LIMIT 1")
                .bind(filename).bind(family_id).fetch_optional(p).await?.is_some()
        }
        (DbPool::Postgres(p), Some(fid), None) => {
            sqlx::query("SELECT 1 FROM files WHERE filename = $1 AND folder_id = $2 AND family_id = $3 AND deleted_at IS NULL LIMIT 1")
                .bind(filename).bind(fid as i32).bind(family_id).fetch_optional(p).await?.is_some()
        }
        (DbPool::Postgres(p), None, Some(eid)) => {
            sqlx::query("SELECT 1 FROM files WHERE filename = $1 AND folder_id IS NULL AND family_id = $2 AND deleted_at IS NULL AND id != $3 LIMIT 1")
                .bind(filename).bind(family_id).bind(eid as i32).fetch_optional(p).await?.is_some()
        }
        (DbPool::Postgres(p), Some(fid), Some(eid)) => {
            sqlx::query("SELECT 1 FROM files WHERE filename = $1 AND folder_id = $2 AND family_id = $3 AND deleted_at IS NULL AND id != $4 LIMIT 1")
                .bind(filename).bind(fid as i32).bind(family_id).bind(eid as i32).fetch_optional(p).await?.is_some()
        }
    };
    Ok(exists)
}

#[allow(clippy::too_many_arguments)]
async fn insert_file_record(
    pool: &DbPool,
    filename: &str,
    file_type: &str,
    size_bytes: i64,
    uploader_id: i64,
    folder_id: Option<i64>,
    family_id: &str,
    storage_provider: &str,
    local_file_id: Option<&str>,
    cloud_file_id: Option<&str>,
    google_drive_file_id: Option<&str>,
    cloud_link: Option<&str>,
    pending_sync: bool,
    pending_sync_at: Option<chrono::DateTime<Utc>>,
    synced_to: Option<&str>,
    primary_storage: &str,
    storage_account_id: Option<i64>,
    now: chrono::DateTime<Utc>,
    uploader_email: &str,
) -> Result<FileRow, sqlx::Error> {
    let legacy_id = cloud_file_id.or(local_file_id);
    let id: i64 = match pool {
        DbPool::Sqlite(p) => {
            let res = sqlx::query(
                "INSERT INTO files (filename, file_type, size_bytes, uploader_id, folder_id, family_id, upload_date,
                 storage_provider, file_id, local_file_id, cloud_file_id, google_drive_file_id, primary_storage,
                 backup_status, cloud_link, pending_sync, pending_sync_at, synced_to, sync_retry_count, storage_account_id)
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 'none', ?, ?, ?, ?, 0, ?)",
            )
            .bind(filename)
            .bind(file_type)
            .bind(size_bytes)
            .bind(uploader_id)
            .bind(folder_id)
            .bind(family_id)
            .bind(now)
            .bind(storage_provider)
            .bind(legacy_id)
            .bind(local_file_id)
            .bind(cloud_file_id)
            .bind(google_drive_file_id)
            .bind(primary_storage)
            .bind(cloud_link)
            .bind(pending_sync)
            .bind(pending_sync_at)
            .bind(synced_to)
            .bind(storage_account_id)
            .execute(p)
            .await?;
            res.last_insert_rowid()
        }
        DbPool::Postgres(p) => {
            let row_id: i32 = sqlx::query_scalar(
                "INSERT INTO files (filename, file_type, size_bytes, uploader_id, folder_id, family_id, upload_date,
                 storage_provider, file_id, local_file_id, cloud_file_id, google_drive_file_id, primary_storage,
                 backup_status, cloud_link, pending_sync, pending_sync_at, synced_to, sync_retry_count, storage_account_id)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, 'none', $14, $15, $16, $17, 0, $18)
                 RETURNING id",
            )
            .bind(filename)
            .bind(file_type)
            .bind(size_bytes)
            .bind(uploader_id as i32)
            .bind(folder_id.map(|v| v as i32))
            .bind(family_id)
            .bind(now)
            .bind(storage_provider)
            .bind(legacy_id)
            .bind(local_file_id)
            .bind(cloud_file_id)
            .bind(google_drive_file_id)
            .bind(primary_storage)
            .bind(cloud_link)
            .bind(pending_sync)
            .bind(pending_sync_at)
            .bind(synced_to)
            .bind(storage_account_id.map(|v| v as i32))
            .fetch_one(p)
            .await?;
            row_id as i64
        }
    };

    Ok(FileRow {
        id,
        filename: filename.to_string(),
        file_type: file_type.to_string(),
        size_bytes,
        uploader_id: Some(uploader_id),
        uploader_email: Some(uploader_email.to_string()),
        folder_id,
        family_id: family_id.to_string(),
        upload_date: now,
        deleted_at: None,
        deletion_batch_id: None,
        storage_provider: storage_provider.to_string(),
        legacy_file_id: legacy_id.map(|s| s.to_string()),
        local_file_id: local_file_id.map(|s| s.to_string()),
        cloud_file_id: cloud_file_id.map(|s| s.to_string()),
        google_drive_file_id: google_drive_file_id.map(|s| s.to_string()),
        primary_storage: Some(primary_storage.to_string()),
        backup_status: Some("none".to_string()),
        cloud_link: cloud_link.map(|s| s.to_string()),
        pending_sync,
        pending_sync_at,
        synced_to: synced_to.map(|s| s.to_string()),
        lock_acquired_at: None,
        lock_holder: None,
        sync_retry_count: 0,
        storage_account_id,
    })
}

fn format_bytes(b: i64) -> String {
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    const KB: f64 = 1024.0;
    let bf = b as f64;
    if b >= 1024 * 1024 * 1024 {
        format!("{:.1} GB", bf / GB)
    } else if b >= 1024 * 1024 {
        format!("{:.1} MB", bf / MB)
    } else if b >= 1024 {
        format!("{:.1} KB", bf / KB)
    } else {
        format!("{b} bytes")
    }
}

use crate::crypto::{hash_password, verify_password};
use crate::db::models::SharedLinkRow;
use crate::db::repo::{get_file_for_family, map_shared_link_pg, map_shared_link_sq};
use crate::db::DbPool;
use crate::error::{AppError, AppResult};
use crate::middleware::auth::require_session;
use crate::middleware::client_ip::ClientIp;
use crate::routes::files::stream_file_response;
use crate::services::audit::log_action;
use crate::state::AppState;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use axum::Json;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use chrono::{DateTime, Utc};
use rand::RngCore;
use serde::Deserialize;
use serde_json::{json, Value};

#[derive(Debug, Deserialize)]
pub struct ShareLinkCreate {
    pub password: Option<String>,
    pub expires_at: Option<DateTime<Utc>>,
    pub max_downloads: Option<i64>,
}

#[derive(Debug, Deserialize)]
pub struct SharePasswordVerify {
    pub password: String,
}

fn generate_share_token() -> String {
    let mut bytes = [0u8; 16];
    rand::thread_rng().fill_bytes(&mut bytes);
    URL_SAFE_NO_PAD.encode(bytes)
}

pub async fn create_share_link(
    State(state): State<AppState>,
    headers: HeaderMap,
    ClientIp(ip): ClientIp,
    Path(file_id): Path<i64>,
    Json(body): Json<ShareLinkCreate>,
) -> AppResult<(StatusCode, Json<Value>)> {
    let user = require_session(&state, &headers).await?;
    let family_id = user
        .family_id
        .as_deref()
        .ok_or_else(|| AppError::not_found("File not found"))?;
    let file = get_file_for_family(&state.db, file_id, family_id, false)
        .await?
        .ok_or_else(|| AppError::not_found("File not found"))?;

    if let Some(ref pw) = body.password {
        let len = pw.chars().count();
        if !(4..=50).contains(&len) {
            return Err(AppError::UnprocessableEntity(
                "password must be between 4 and 50 characters".to_string(),
            ));
        }
    }
    if let Some(md) = body.max_downloads {
        if md < 1 {
            return Err(AppError::UnprocessableEntity(
                "max_downloads must be >= 1".to_string(),
            ));
        }
    }

    let token = generate_share_token();
    let pwd_hash = match body.password.as_deref().filter(|s| !s.is_empty()) {
        Some(pw) => Some(hash_password(pw).map_err(AppError::internal)?),
        None => None,
    };
    let now = Utc::now();

    match &state.db {
        DbPool::Sqlite(p) => {
            sqlx::query(
                "INSERT INTO shared_links (id, file_id, family_id, password_hash, expires_at, max_downloads, download_count, created_at, created_by)
                 VALUES (?, ?, ?, ?, ?, ?, 0, ?, ?)",
            )
            .bind(&token)
            .bind(file_id)
            .bind(family_id)
            .bind(&pwd_hash)
            .bind(body.expires_at)
            .bind(body.max_downloads)
            .bind(now)
            .bind(user.id)
            .execute(p)
            .await?;
        }
        DbPool::Postgres(p) => {
            sqlx::query(
                "INSERT INTO shared_links (id, file_id, family_id, password_hash, expires_at, max_downloads, download_count, created_at, created_by)
                 VALUES ($1, $2, $3, $4, $5, $6, 0, $7, $8)",
            )
            .bind(&token)
            .bind(file_id as i32)
            .bind(family_id)
            .bind(&pwd_hash)
            .bind(body.expires_at)
            .bind(body.max_downloads.map(|v| v as i32))
            .bind(now)
            .bind(user.id as i32)
            .execute(p)
            .await?;
        }
    }

    let base = state.config.backend_url.trim_end_matches('/');
    let share_url = format!("{base}/shared.html?token={token}");

    log_action(
        &state.db,
        "CREATE_SHARE_LINK",
        Some(user.id),
        Some(family_id),
        &ip,
        Some(&format!("Created share link for: {}", file.filename)),
    )
    .await;
    state.caches.invalidate_family(family_id);

    Ok((
        StatusCode::CREATED,
        Json(json!({
            "token": token,
            "file_id": file_id,
            "share_link": share_url,
            "is_password_protected": pwd_hash.is_some(),
            "expires_at": body.expires_at,
            "max_downloads": body.max_downloads,
            "download_count": 0,
            "created_at": now,
        })),
    ))
}

pub async fn get_file_share_links(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(file_id): Path<i64>,
) -> AppResult<Json<Value>> {
    let user = require_session(&state, &headers).await?;
    let family_id = user
        .family_id
        .as_deref()
        .ok_or_else(|| AppError::not_found("File not found"))?;
    if get_file_for_family(&state.db, file_id, family_id, false)
        .await?
        .is_none()
    {
        return Err(AppError::not_found("File not found"));
    }

    let links: Vec<SharedLinkRow> = match &state.db {
        DbPool::Sqlite(p) => {
            sqlx::query("SELECT * FROM shared_links WHERE file_id = ? AND family_id = ?")
                .bind(file_id)
                .bind(family_id)
                .fetch_all(p)
                .await?
                .iter()
                .map(map_shared_link_sq)
                .collect()
        }
        DbPool::Postgres(p) => {
            sqlx::query("SELECT * FROM shared_links WHERE file_id = $1 AND family_id = $2")
                .bind(file_id as i32)
                .bind(family_id)
                .fetch_all(p)
                .await?
                .iter()
                .map(map_shared_link_pg)
                .collect()
        }
    };

    let base = state.config.backend_url.trim_end_matches('/');
    let out: Vec<Value> = links
        .into_iter()
        .map(|l| {
            json!({
                "token": l.id,
                "file_id": l.file_id,
                "share_link": format!("{base}/shared.html?token={}", l.id),
                "is_password_protected": l.password_hash.is_some(),
                "expires_at": l.expires_at,
                "max_downloads": l.max_downloads,
                "download_count": l.download_count,
                "created_at": l.created_at,
            })
        })
        .collect();
    Ok(Json(Value::Array(out)))
}

pub async fn revoke_share_link(
    State(state): State<AppState>,
    headers: HeaderMap,
    ClientIp(ip): ClientIp,
    Path(token): Path<String>,
) -> AppResult<StatusCode> {
    let user = require_session(&state, &headers).await?;
    let family_id = user
        .family_id
        .as_deref()
        .ok_or_else(|| AppError::not_found("SharedLink not found"))?;
    let link = find_shared_link(&state.db, &token)
        .await?
        .filter(|l| l.family_id == family_id)
        .ok_or_else(|| AppError::not_found("SharedLink not found"))?;

    match &state.db {
        DbPool::Sqlite(p) => {
            sqlx::query("DELETE FROM shared_links WHERE id = ?")
                .bind(&link.id)
                .execute(p)
                .await?;
        }
        DbPool::Postgres(p) => {
            sqlx::query("DELETE FROM shared_links WHERE id = $1")
                .bind(&link.id)
                .execute(p)
                .await?;
        }
    }

    log_action(
        &state.db,
        "REVOKE_SHARE_LINK",
        Some(user.id),
        Some(family_id),
        &ip,
        Some(&format!("Revoked share link for file ID: {}", link.file_id)),
    )
    .await;
    state.caches.invalidate_family(family_id);

    Ok(StatusCode::NO_CONTENT)
}

pub async fn get_public_share_info(
    State(state): State<AppState>,
    Path(token): Path<String>,
) -> AppResult<Json<Value>> {
    let (link, file) = load_valid_public_link(&state.db, &token).await?;
    Ok(Json(json!({
        "filename": file.filename,
        "file_type": file.file_type,
        "size_bytes": file.size_bytes,
        "is_password_protected": link.password_hash.is_some(),
        "expires_at": link.expires_at,
    })))
}

pub async fn download_public_shared_file(
    State(state): State<AppState>,
    ClientIp(ip): ClientIp,
    Path(token): Path<String>,
    body: axum::body::Bytes,
) -> AppResult<Response> {
    if state
        .rate_limiter
        .is_rate_limited(&format!("shared_download:{token}:{ip}"), 10, 3600, true)
        .await
    {
        return Err(AppError::too_many(
            "Too many download attempts for this shared link. Please try again in an hour.",
        ));
    }

    let (link, file) = load_valid_public_link(&state.db, &token).await?;

    let password_in: Option<SharePasswordVerify> = if body.is_empty() {
        None
    } else {
        serde_json::from_slice(&body).ok()
    };

    if let Some(ref hash) = link.password_hash {
        let fail_key = format!("shared_password_failed:{token}:{ip}");
        if state
            .rate_limiter
            .is_rate_limited(&fail_key, 5, 600, false)
            .await
        {
            return Err(AppError::too_many(
                "Too many incorrect password attempts. Please try again in 10 minutes.",
            ));
        }
        let provided = password_in
            .as_ref()
            .map(|p| p.password.as_str())
            .filter(|s| !s.is_empty());
        let Some(pw) = provided else {
            return Err(AppError::unauthorized(
                "Password is required for this shared link.",
            ));
        };
        if !verify_password(pw, hash) {
            let _ = state
                .rate_limiter
                .is_rate_limited(&fail_key, 5, 600, true)
                .await;
            return Err(AppError::unauthorized("Incorrect password."));
        }
    }

    let resp = stream_file_response(&state, &file, None, true).await?;

    match &state.db {
        DbPool::Sqlite(p) => {
            let _ = sqlx::query(
                "UPDATE shared_links SET download_count = download_count + 1 WHERE id = ?",
            )
            .bind(&link.id)
            .execute(p)
            .await;
        }
        DbPool::Postgres(p) => {
            let _ = sqlx::query(
                "UPDATE shared_links SET download_count = download_count + 1 WHERE id = $1",
            )
            .bind(&link.id)
            .execute(p)
            .await;
        }
    }

    log_action(
        &state.db,
        "DOWNLOAD_SHARED_FILE",
        None,
        Some(&file.family_id),
        &ip,
        Some(&format!(
            "Public download of shared file: {} (Link token: {token})",
            file.filename
        )),
    )
    .await;

    Ok(resp)
}

async fn find_shared_link(
    pool: &DbPool,
    token: &str,
) -> Result<Option<SharedLinkRow>, sqlx::Error> {
    match pool {
        DbPool::Sqlite(p) => Ok(sqlx::query("SELECT * FROM shared_links WHERE id = ?")
            .bind(token)
            .fetch_optional(p)
            .await?
            .as_ref()
            .map(map_shared_link_sq)),
        DbPool::Postgres(p) => Ok(sqlx::query("SELECT * FROM shared_links WHERE id = $1")
            .bind(token)
            .fetch_optional(p)
            .await?
            .as_ref()
            .map(map_shared_link_pg)),
    }
}

async fn load_valid_public_link(
    pool: &DbPool,
    token: &str,
) -> AppResult<(SharedLinkRow, crate::db::models::FileRow)> {
    let link = find_shared_link(pool, token)
        .await?
        .ok_or_else(|| AppError::not_found("Shared link not found or expired"))?;
    let file = get_file_for_family(pool, link.file_id, &link.family_id, false)
        .await?
        .ok_or_else(|| AppError::not_found("Shared link not found or expired"))?;

    if let Some(exp) = link.expires_at {
        if exp < Utc::now() {
            return Err(AppError::not_found("Shared link not found or expired"));
        }
    }
    if let Some(max_dl) = link.max_downloads {
        if max_dl > 0 && link.download_count >= max_dl {
            return Err(AppError::not_found("Shared link not found or expired"));
        }
    }
    Ok((link, file))
}

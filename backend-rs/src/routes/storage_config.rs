use crate::crypto::{create_oauth_state_token, decode_oauth_state_token};
use crate::db::models::StorageAccountRow;
use crate::db::repo::{
    compute_family_storage_summary, get_family_by_id, get_storage_account, get_user_by_id,
    list_storage_accounts, map_account_pg, map_account_sq, pg_i64, AccountQuotaBreakdown,
};
use crate::db::DbPool;
use crate::error::{AppError, AppResult};
use crate::middleware::auth::{get_membership_role, require_admin, require_session};
use crate::state::AppState;
use crate::storage::{has_valid_google_creds, unix_now_f64};
use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use axum::response::Redirect;
use axum::Json;
use chrono::Utc;
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::Row;

const QUOTA_REFRESH_TTL_SECONDS: i64 = 300;

#[derive(Debug, Deserialize)]
pub struct StorageAccountUpdate {
    pub label: Option<String>,
    pub priority: Option<i64>,
    pub user_id: Option<i64>,
}

#[derive(Debug, Deserialize)]
pub struct OAuthUrlRequest {
    pub client_id: Option<String>,
    pub client_secret: Option<String>,
    pub action: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct StorageModeUpdate {
    pub storage_provider: String,
}

#[derive(Debug, Deserialize)]
pub struct OAuthCallbackQuery {
    pub code: Option<String>,
    pub state: Option<String>,
    pub error: Option<String>,
    pub error_description: Option<String>,
}

async fn serialize_account(
    state: &AppState,
    acct: &StorageAccountRow,
    breakdown: Option<&AccountQuotaBreakdown>,
) -> Value {
    let mut member_username: Option<String> = None;
    let mut member_email: Option<String> = None;
    let mut member_role: Option<String> = None;

    if let Some(uid) = acct.user_id {
        if let Ok(Some(u)) = get_user_by_id(&state.db, uid).await {
            member_username = Some(u.username);
            member_email = Some(u.email);
            member_role = Some(u.role);
        }
    } else if let Some(ref em) = acct.email {
        let matched: Option<(i64, String, String, String)> = match &state.db {
            DbPool::Sqlite(p) => sqlx::query(
                "SELECT u.id, u.username, u.email, u.role FROM family_members fm
                 JOIN users u ON u.id = fm.user_id
                 WHERE fm.family_id = ? AND LOWER(u.email) = LOWER(?) LIMIT 1",
            )
            .bind(&acct.family_id)
            .bind(em.trim())
            .fetch_optional(p)
            .await
            .ok()
            .flatten()
            .map(|r| {
                (
                    r.get("id"),
                    r.get("username"),
                    r.get("email"),
                    r.get("role"),
                )
            }),
            DbPool::Postgres(p) => sqlx::query(
                "SELECT u.id, u.username, u.email, u.role FROM family_members fm
                 JOIN users u ON u.id = fm.user_id
                 WHERE fm.family_id = $1 AND LOWER(u.email) = LOWER($2) LIMIT 1",
            )
            .bind(&acct.family_id)
            .bind(em.trim())
            .fetch_optional(p)
            .await
            .ok()
            .flatten()
            .map(|r| {
                (
                    pg_i64(&r, "id"),
                    r.get("username"),
                    r.get("email"),
                    r.get("role"),
                )
            }),
        };
        if let Some((uid, un, uem, ur)) = matched {
            member_username = Some(un);
            member_email = Some(uem);
            member_role = Some(ur);
            match &state.db {
                DbPool::Sqlite(p) => {
                    let _ = sqlx::query("UPDATE storage_accounts SET user_id = ? WHERE id = ?")
                        .bind(uid)
                        .bind(acct.id)
                        .execute(p)
                        .await;
                }
                DbPool::Postgres(p) => {
                    let _ = sqlx::query("UPDATE storage_accounts SET user_id = $1 WHERE id = $2")
                        .bind(uid as i32)
                        .bind(acct.id as i32)
                        .execute(p)
                        .await;
                }
            }
        }
    }

    let famdoc_used = breakdown.map(|b| b.famdoc_used_bytes).unwrap_or(0);
    let drive_used = breakdown
        .map(|b| b.drive_used_bytes)
        .unwrap_or_else(|| acct.cached_quota_used.unwrap_or(0).max(0));
    let other_used = breakdown
        .map(|b| b.other_used_bytes)
        .unwrap_or_else(|| (drive_used - famdoc_used).max(0));
    let raw_cap = breakdown
        .and_then(|b| b.raw_capacity_bytes)
        .or_else(|| acct.cached_quota_total.filter(|&l| l > 0));
    let avail = breakdown
        .and_then(|b| b.available_bytes)
        .or_else(|| raw_cap.map(|limit| (limit - drive_used).max(0)));
    let eff_cap = breakdown
        .and_then(|b| b.effective_capacity_bytes)
        .or_else(|| avail.map(|a| a.saturating_add(famdoc_used)));
    let is_unlimited = acct.cached_quota_total.is_none() && acct.quota_checked_at.is_some();

    json!({
        "id": acct.id,
        "family_id": acct.family_id,
        "provider": acct.provider,
        "external_account_id": acct.external_account_id,
        "email": acct.email,
        "label": acct.label,
        "vault_folder_id": acct.vault_folder_id,
        "status": acct.status,
        "priority": acct.priority,
        "user_id": acct.user_id,
        "member_username": member_username,
        "member_email": member_email,
        "member_role": member_role,
        "cached_quota_total": acct.cached_quota_total,
        "cached_quota_used": acct.cached_quota_used,
        "raw_capacity_bytes": raw_cap,
        "drive_used_bytes": drive_used,
        "famdoc_used_bytes": famdoc_used,
        "other_used_bytes": other_used,
        "available_bytes": avail,
        "effective_capacity_bytes": eff_cap,
        "is_unlimited": is_unlimited,
        "quota_checked_at": acct.quota_checked_at,
        "created_at": acct.created_at,
        "disconnected_at": acct.disconnected_at,
    })
}

pub async fn get_storage_config(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> AppResult<Json<Value>> {
    let user = require_session(&state, &headers).await?;
    let family_id = user
        .family_id
        .as_deref()
        .ok_or_else(|| AppError::not_found("Family record not found"))?;
    let mut family = get_family_by_id(&state.db, family_id)
        .await?
        .ok_or_else(|| AppError::not_found("Family record not found"))?;

    state
        .storage
        .initialize_family_storage(&state.db, &mut family)
        .await?;
    let fam_cfg = state.storage.decrypt_family_config(&family);
    let mut accounts = list_storage_accounts(&state.db, family_id, false).await?;

    // Self-healing backfill for legacy single Google config on families table
    if accounts.is_empty() && !fam_cfg.is_null() {
        let g_cfg = fam_cfg.get("google").unwrap_or(&fam_cfg);
        if has_valid_google_creds(g_cfg) {
            let email = g_cfg
                .get("email")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string())
                .unwrap_or_else(|| format!("{} (Google)", family.name));
            let enc = state.fernet.encrypt_config(g_cfg);
            let now = Utc::now();
            let inserted = match &state.db {
                DbPool::Sqlite(p) => sqlx::query(
                    "INSERT INTO storage_accounts (family_id, provider, email, label, vault_folder_id, config, status, priority, created_at)
                     VALUES (?, 'google', ?, 'Primary Google Drive', ?, ?, 'active', 0, ?) RETURNING *",
                )
                .bind(family_id)
                .bind(&email)
                .bind(&family.vault_folder_id)
                .bind(&enc)
                .bind(now)
                .fetch_optional(p)
                .await
                .ok()
                .flatten()
                .as_ref()
                .map(map_account_sq),
                DbPool::Postgres(p) => sqlx::query(
                    "INSERT INTO storage_accounts (family_id, provider, email, label, vault_folder_id, config, status, priority, created_at)
                     VALUES ($1, 'google', $2, 'Primary Google Drive', $3, $4, 'active', 0, $5) RETURNING *",
                )
                .bind(family_id)
                .bind(&email)
                .bind(&family.vault_folder_id)
                .bind(&enc)
                .bind(now)
                .fetch_optional(p)
                .await
                .ok()
                .flatten()
                .as_ref()
                .map(map_account_pg),
            };
            if let Some(a) = inserted {
                accounts.push(a);
            }
        }
    }

    // Refresh stale Drive quotas (300s TTL; skips accounts without valid Google OAuth creds)
    let now = Utc::now();
    let mut refreshed_any = false;
    for acct in accounts.iter_mut() {
        if acct.status != "active" || acct.provider != "google" {
            continue;
        }
        let is_stale = acct
            .quota_checked_at
            .map(|checked| (now - checked).num_seconds() >= QUOTA_REFRESH_TTL_SECONDS)
            .unwrap_or(true);
        if is_stale && has_valid_google_creds(&state.storage.decrypt_account_config(acct)) {
            let prev_total = acct.cached_quota_total;
            let prev_used = acct.cached_quota_used;
            let _ = state
                .storage
                .get_or_refresh_free_space(&state.db, acct)
                .await;
            if acct.cached_quota_total != prev_total || acct.cached_quota_used != prev_used {
                refreshed_any = true;
            }
        }
    }
    if refreshed_any {
        state.caches.invalidate_family(family_id);
    }

    let summary = compute_family_storage_summary(&state.db, &family, &accounts).await?;

    let active: Vec<&StorageAccountRow> =
        accounts.iter().filter(|a| a.status == "active").collect();
    let valid_active: Vec<&StorageAccountRow> = active
        .iter()
        .copied()
        .filter(|a| has_valid_google_creds(&state.storage.decrypt_account_config(a)))
        .collect();

    let google_configured = !valid_active.is_empty()
        || fam_cfg
            .get("google")
            .unwrap_or(&fam_cfg)
            .get("refresh_token")
            .and_then(|v| v.as_str())
            .is_some_and(|s| !s.is_empty());

    let provider = family.storage_provider.as_deref().unwrap_or("local");

    let mut user_contributed = 0i64;
    let mut user_available = 0i64;
    let mut user_connected = false;
    for acct in &active {
        let email_match = acct
            .email
            .as_deref()
            .is_some_and(|e| e.eq_ignore_ascii_case(&user.email));
        if acct.user_id == Some(user.id) || email_match {
            user_connected = true;
            if let Some(bd) = summary.by_account.get(&acct.id) {
                if let Some(eff) = bd.effective_capacity_bytes {
                    user_contributed = user_contributed.saturating_add(eff);
                }
                if let Some(av) = bd.available_bytes {
                    user_available = user_available.saturating_add(av);
                }
            }
        }
    }

    let mut serialized_accounts = Vec::with_capacity(accounts.len());
    for a in &accounts {
        serialized_accounts.push(serialize_account(&state, a, summary.by_account.get(&a.id)).await);
    }

    let primary_acct = valid_active.first().or_else(|| active.first()).copied();
    let first_client_id = primary_acct
        .and_then(|a| {
            state
                .storage
                .decrypt_account_config(a)
                .get("client_id")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string())
        })
        .or_else(|| {
            fam_cfg
                .get("google")
                .unwrap_or(&fam_cfg)
                .get("client_id")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string())
        })
        .or_else(|| {
            (!state.config.google_client_id.is_empty())
                .then(|| state.config.google_client_id.clone())
        });
    let first_email = primary_acct.and_then(|a| a.email.clone());
    let has_env =
        !state.config.google_client_id.is_empty() && !state.config.google_client_secret.is_empty();

    Ok(Json(json!({
        "storage_provider": provider,
        "is_configured": provider != "local",
        "email": first_email,
        "folder_id": family.vault_folder_id,
        "client_id": first_client_id,
        "google_configured": google_configured,
        "has_env_credentials": has_env,
        "user_contributed_storage_bytes": user_contributed,
        "user_available_storage_bytes": user_available,
        "user_has_connected_account": user_connected,
        "accounts": serialized_accounts,
        "total_capacity_bytes": summary.effective_capacity_bytes,
        "total_used_bytes": summary.famdoc_used_bytes,
        "available_bytes": summary.available_bytes,
        "free_bytes": summary.available_bytes,
        "raw_capacity_bytes": summary.raw_capacity_bytes,
        "drive_used_bytes": summary.drive_used_bytes,
        "other_used_bytes": summary.other_used_bytes,
        "has_unlimited_account": summary.has_unlimited_account,
        "is_pooling_active": summary.uses_pooled_drives,
        "mega_configured": false,
        "storage_mode": "failover",
        "primary_provider": "google",
    })))
}

pub async fn list_accounts(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> AppResult<Json<Value>> {
    let user = require_session(&state, &headers).await?;
    let Some(family_id) = user.family_id.as_deref() else {
        return Ok(Json(Value::Array(vec![])));
    };
    let family = get_family_by_id(&state.db, family_id).await?;
    let accounts = list_storage_accounts(&state.db, family_id, false).await?;
    let by_account = if let Some(ref fam) = family {
        compute_family_storage_summary(&state.db, fam, &accounts)
            .await?
            .by_account
    } else {
        std::collections::HashMap::new()
    };
    let mut out = Vec::with_capacity(accounts.len());
    for a in &accounts {
        out.push(serialize_account(&state, a, by_account.get(&a.id)).await);
    }
    Ok(Json(Value::Array(out)))
}

pub async fn update_account(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(account_id): Path<i64>,
    Json(payload): Json<StorageAccountUpdate>,
) -> AppResult<Json<Value>> {
    let user = require_admin(&state, &headers).await?;
    let family_id = user
        .family_id
        .as_deref()
        .ok_or_else(|| AppError::not_found("Storage account not found"))?;
    let mut acct = get_storage_account(&state.db, account_id)
        .await?
        .filter(|a| a.family_id == family_id)
        .ok_or_else(|| AppError::not_found("Storage account not found"))?;

    if let Some(ref lbl) = payload.label {
        acct.label = Some(lbl.trim().to_string());
    }
    if let Some(prio) = payload.priority {
        acct.priority = prio;
    }
    if let Some(uid) = payload.user_id {
        if uid == 0 {
            acct.user_id = None;
        } else {
            if get_membership_role(&state.db, family_id, uid)
                .await?
                .is_none()
            {
                return Err(AppError::bad_request(
                    "Specified user does not belong to your family.",
                ));
            }
            acct.user_id = Some(uid);
        }
    }

    match &state.db {
        DbPool::Sqlite(p) => {
            sqlx::query(
                "UPDATE storage_accounts SET label = ?, priority = ?, user_id = ? WHERE id = ?",
            )
            .bind(&acct.label)
            .bind(acct.priority)
            .bind(acct.user_id)
            .bind(acct.id)
            .execute(p)
            .await?;
        }
        DbPool::Postgres(p) => {
            sqlx::query(
                "UPDATE storage_accounts SET label = $1, priority = $2, user_id = $3 WHERE id = $4",
            )
            .bind(&acct.label)
            .bind(acct.priority as i32)
            .bind(acct.user_id.map(|v| v as i32))
            .bind(acct.id as i32)
            .execute(p)
            .await?;
        }
    }

    state.caches.invalidate_family(family_id);
    let family = get_family_by_id(&state.db, family_id).await?;
    let bd = if let Some(ref fam) = family {
        let accounts = list_storage_accounts(&state.db, family_id, false).await?;
        compute_family_storage_summary(&state.db, fam, &accounts)
            .await?
            .by_account
            .remove(&acct.id)
    } else {
        None
    };
    Ok(Json(serialize_account(&state, &acct, bd.as_ref()).await))
}

pub async fn disconnect_account(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(account_id): Path<i64>,
) -> AppResult<Json<Value>> {
    let user = require_session(&state, &headers).await?;
    let family_id = user
        .family_id
        .as_deref()
        .ok_or_else(|| AppError::not_found("Storage account not found"))?;
    let acct = get_storage_account(&state.db, account_id)
        .await?
        .filter(|a| a.family_id == family_id)
        .ok_or_else(|| AppError::not_found("Storage account not found"))?;

    let is_owner = acct.user_id == Some(user.id)
        || acct
            .email
            .as_deref()
            .is_some_and(|e| e.eq_ignore_ascii_case(&user.email));
    if user.role != "admin" && !is_owner {
        return Err(AppError::forbidden(
            "You can only disconnect your own connected storage drive.",
        ));
    }

    if matches!(acct.status.as_str(), "disconnecting" | "disconnected") {
        return Ok(Json(json!({
            "status": acct.status,
            "message": "Account disconnect already in progress or completed"
        })));
    }

    match &state.db {
        DbPool::Sqlite(p) => {
            sqlx::query("UPDATE storage_accounts SET status = 'disconnecting' WHERE id = ?")
                .bind(account_id)
                .execute(p)
                .await?;
        }
        DbPool::Postgres(p) => {
            sqlx::query("UPDATE storage_accounts SET status = 'disconnecting' WHERE id = $1")
                .bind(account_id as i32)
                .execute(p)
                .await?;
        }
    }

    state.caches.invalidate_family(family_id);

    let db = state.db.clone();
    let storage = state.storage.clone();
    tokio::spawn(async move {
        storage.migrate_account_files(&db, account_id).await;
    });

    Ok(Json(json!({
        "status": "disconnecting",
        "message": "File migration initiated in background"
    })))
}

pub async fn delete_account(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(account_id): Path<i64>,
) -> AppResult<Json<Value>> {
    let user = require_admin(&state, &headers).await?;
    let family_id = user
        .family_id
        .as_deref()
        .ok_or_else(|| AppError::not_found("Storage account not found"))?;
    let acct = get_storage_account(&state.db, account_id)
        .await?
        .filter(|a| a.family_id == family_id)
        .ok_or_else(|| AppError::not_found("Storage account not found"))?;

    let file_count: i64 = match &state.db {
        DbPool::Sqlite(p) => {
            sqlx::query_scalar("SELECT COUNT(*) FROM files WHERE storage_account_id = ?")
                .bind(acct.id)
                .fetch_one(p)
                .await?
        }
        DbPool::Postgres(p) => {
            sqlx::query_scalar(
                "SELECT CAST(COUNT(*) AS BIGINT) FROM files WHERE storage_account_id = $1",
            )
            .bind(acct.id as i32)
            .fetch_one(p)
            .await?
        }
    };
    if file_count > 0 {
        return Err(AppError::bad_request(format!(
            "Cannot delete storage account while {file_count} files still reference it. Disconnect the account first to migrate files."
        )));
    }

    match &state.db {
        DbPool::Sqlite(p) => {
            sqlx::query("DELETE FROM storage_accounts WHERE id = ?")
                .bind(acct.id)
                .execute(p)
                .await?;
        }
        DbPool::Postgres(p) => {
            sqlx::query("DELETE FROM storage_accounts WHERE id = $1")
                .bind(acct.id as i32)
                .execute(p)
                .await?;
        }
    }

    state.caches.invalidate_family(family_id);

    Ok(Json(json!({
        "status": "success",
        "message": "Storage account deleted successfully"
    })))
}

pub async fn get_oauth_url(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<OAuthUrlRequest>,
) -> AppResult<Json<Value>> {
    let user = require_session(&state, &headers).await?;
    let family_id = user
        .family_id
        .as_deref()
        .ok_or_else(|| AppError::not_found("Family record not found"))?;
    let family = get_family_by_id(&state.db, family_id)
        .await?
        .ok_or_else(|| AppError::not_found("Family record not found"))?;

    let mut cfg = state.storage.decrypt_family_config(&family);
    let client_id = req
        .client_id
        .filter(|s| !s.is_empty())
        .or_else(|| {
            (!state.config.google_client_id.is_empty())
                .then(|| state.config.google_client_id.clone())
        })
        .or_else(|| {
            cfg.get("client_id")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string())
        })
        .or_else(|| {
            cfg.get("pending_client_id")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string())
        });
    let client_secret = req
        .client_secret
        .filter(|s| !s.is_empty())
        .or_else(|| {
            (!state.config.google_client_secret.is_empty())
                .then(|| state.config.google_client_secret.clone())
        })
        .or_else(|| {
            cfg.get("client_secret")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string())
        })
        .or_else(|| {
            cfg.get("pending_client_secret")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string())
        });

    let (Some(cid), Some(csec)) = (client_id, client_secret) else {
        return Err(AppError::bad_request(
            "Google OAuth Client ID and Client Secret must be configured in environment or provided in request",
        ));
    };

    // Security fix: store client_id/client_secret encrypted in DB, NOT inside URL state JWT
    if let Some(obj) = cfg.as_object_mut() {
        obj.insert("pending_client_id".to_string(), json!(cid));
        obj.insert("pending_client_secret".to_string(), json!(csec));
    } else {
        cfg = json!({
            "pending_client_id": cid,
            "pending_client_secret": csec,
        });
    }
    let encrypted = state.fernet.encrypt_config(&cfg);
    match &state.db {
        DbPool::Sqlite(p) => {
            sqlx::query("UPDATE families SET storage_config = ? WHERE id = ?")
                .bind(&encrypted)
                .bind(family_id)
                .execute(p)
                .await?;
        }
        DbPool::Postgres(p) => {
            sqlx::query("UPDATE families SET storage_config = $1 WHERE id = $2")
                .bind(&encrypted)
                .bind(family_id)
                .execute(p)
                .await?;
        }
    }

    let state_token = create_oauth_state_token(
        &state.config.jwt_secret,
        &state.config.jwt_algorithm,
        family_id,
        user.id,
        req.action.as_deref().unwrap_or("connect"),
    )
    .map_err(AppError::internal)?;

    let redirect_uri = format!(
        "{}/api/storage/oauth2callback",
        state.config.backend_url.trim_end_matches('/')
    );
    let url = format!(
        "https://accounts.google.com/o/oauth2/v2/auth?client_id={}&redirect_uri={}&response_type=code&scope={}&access_type=offline&prompt={}&state={}",
        urlencoding::encode(&cid),
        urlencoding::encode(&redirect_uri),
        urlencoding::encode("https://www.googleapis.com/auth/drive.file https://www.googleapis.com/auth/userinfo.email openid"),
        urlencoding::encode("select_account consent"),
        urlencoding::encode(&state_token),
    );
    Ok(Json(json!({ "url": url })))
}

pub async fn oauth2callback(
    State(state): State<AppState>,
    Query(q): Query<OAuthCallbackQuery>,
) -> Redirect {
    let fe_base = state.config.frontend_url.trim_end_matches('/');
    let err_redirect = |msg: &str| {
        Redirect::temporary(&format!(
            "{fe_base}/?google_auth=error&detail={}#/storage",
            urlencoding::encode(msg)
        ))
    };

    if let Some(err) = q.error_description.or(q.error) {
        tracing::warn!("Google OAuth callback error: {err}");
        return err_redirect(&err);
    }

    let (Some(code), Some(state_tok)) = (q.code, q.state) else {
        return err_redirect("Missing required OAuth authorization code or state parameter.");
    };

    let claims = match decode_oauth_state_token(
        &state_tok,
        &state.config.jwt_secret,
        &state.config.jwt_algorithm,
    ) {
        Ok(c) => c,
        Err(e) => {
            tracing::error!("JWT state error in oauth2callback: {e}");
            return err_redirect(&format!("OAuth state validation error: {e}"));
        }
    };

    let Ok(Some(family)) = get_family_by_id(&state.db, &claims.family_id).await else {
        return err_redirect("Family record not found.");
    };

    let fam_cfg = state.storage.decrypt_family_config(&family);
    let client_id = fam_cfg
        .get("pending_client_id")
        .or_else(|| fam_cfg.get("client_id"))
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
        .or_else(|| {
            (!state.config.google_client_id.is_empty())
                .then(|| state.config.google_client_id.clone())
        });
    let client_secret = fam_cfg
        .get("pending_client_secret")
        .or_else(|| fam_cfg.get("client_secret"))
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
        .or_else(|| {
            (!state.config.google_client_secret.is_empty())
                .then(|| state.config.google_client_secret.clone())
        });

    let (Some(cid), Some(csec)) = (client_id, client_secret) else {
        return err_redirect("Google OAuth credentials (client_id / client_secret) not found.");
    };

    let redirect_uri = format!(
        "{}/api/storage/oauth2callback",
        state.config.backend_url.trim_end_matches('/')
    );
    let token_resp = match state
        .http_client
        .post("https://oauth2.googleapis.com/token")
        .form(&[
            ("code", code.as_str()),
            ("client_id", cid.as_str()),
            ("client_secret", csec.as_str()),
            ("redirect_uri", redirect_uri.as_str()),
            ("grant_type", "authorization_code"),
        ])
        .timeout(std::time::Duration::from_secs(15))
        .send()
        .await
    {
        Ok(r) => r,
        Err(e) => return err_redirect(&format!("Google token exchange error: {e}")),
    };

    if !token_resp.status().is_success() {
        let txt = token_resp.text().await.unwrap_or_default();
        return err_redirect(&txt);
    }

    let Ok(res) = token_resp.json::<Value>().await else {
        return err_redirect("Invalid token response from Google.");
    };
    let access_token = res
        .get("access_token")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let refresh_token = res
        .get("refresh_token")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
        .or_else(|| {
            fam_cfg
                .get("refresh_token")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string())
        });
    let Some(rtok) = refresh_token.filter(|s| !s.is_empty()) else {
        return err_redirect(
            "No refresh token returned by Google. Please remove app access at myaccount.google.com/permissions and reconnect.",
        );
    };
    let expires_in = res
        .get("expires_in")
        .and_then(|v| v.as_f64())
        .unwrap_or(3600.0);

    let mut active_cfg = json!({
        "client_id": cid,
        "client_secret": csec,
        "access_token": access_token,
        "refresh_token": rtok,
        "expires_at": unix_now_f64() + expires_in,
        "family_id": family.id,
    });

    // Fetch Google userinfo + Drive quota
    let mut ext_id: Option<String> = None;
    let mut email: Option<String> = None;
    let mut quota_limit: Option<i64> = None;
    let mut quota_usage: Option<i64> = None;

    if let Ok(r) = state
        .http_client
        .get("https://www.googleapis.com/oauth2/v3/userinfo")
        .bearer_auth(&access_token)
        .timeout(std::time::Duration::from_secs(10))
        .send()
        .await
    {
        if let Ok(u) = r.json::<Value>().await {
            email = u
                .get("email")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string());
            ext_id = u
                .get("sub")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string())
                .or_else(|| email.clone());
        }
    }
    if let Ok(r) = state
        .http_client
        .get("https://www.googleapis.com/drive/v3/about?fields=user,storageQuota")
        .bearer_auth(&access_token)
        .timeout(std::time::Duration::from_secs(10))
        .send()
        .await
    {
        if let Ok(a) = r.json::<Value>().await {
            if ext_id.is_none() {
                ext_id = a["user"]
                    .get("permissionId")
                    .or_else(|| a["user"].get("emailAddress"))
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string());
            }
            if email.is_none() {
                email = a["user"]
                    .get("emailAddress")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string());
            }
            quota_limit = a["storageQuota"].get("limit").and_then(|v| {
                v.as_str()
                    .and_then(|s| s.parse::<i64>().ok())
                    .or_else(|| v.as_i64())
            });
            quota_usage = a["storageQuota"].get("usage").and_then(|v| {
                v.as_str()
                    .and_then(|s| s.parse::<i64>().ok())
                    .or_else(|| v.as_i64())
            });
        }
    }

    let vault_id = match state
        .storage
        .google
        .ensure_vault_folder(
            &family.name,
            &mut active_cfg,
            Some(&state.db),
            &state.fernet,
        )
        .await
    {
        Ok(id) => id,
        Err(e) => return err_redirect(&format!("Failed to ensure vault folder: {e}")),
    };
    if let Some(obj) = active_cfg.as_object_mut() {
        obj.insert("vault_folder_id".to_string(), json!(vault_id));
    }

    let accounts = list_storage_accounts(&state.db, &family.id, false)
        .await
        .unwrap_or_default();
    let existing = accounts.iter().find(|a| {
        a.provider == "google"
            && ((ext_id.is_some() && a.external_account_id == ext_id)
                || (email.is_some()
                    && a.email
                        .as_deref()
                        .is_some_and(|e| e.eq_ignore_ascii_case(email.as_deref().unwrap_or("")))))
    });

    let enc_cfg = state.fernet.encrypt_config(&active_cfg);
    let now = Utc::now();

    if let Some(ex) = existing {
        match &state.db {
            DbPool::Sqlite(p) => {
                let _ = sqlx::query(
                "UPDATE storage_accounts SET config = ?, vault_folder_id = ?, status = 'active',
                 email = COALESCE(?, email), cached_quota_total = COALESCE(?, cached_quota_total),
                 cached_quota_used = COALESCE(?, cached_quota_used), quota_checked_at = ? WHERE id = ?",
            )
            .bind(&enc_cfg)
            .bind(&vault_id)
            .bind(&email)
            .bind(quota_limit)
            .bind(quota_usage)
            .bind(now)
            .bind(ex.id)
            .execute(p)
            .await;
            }
            DbPool::Postgres(p) => {
                let _ = sqlx::query(
                "UPDATE storage_accounts SET config = $1, vault_folder_id = $2, status = 'active',
                 email = COALESCE($3, email), cached_quota_total = COALESCE($4, cached_quota_total),
                 cached_quota_used = COALESCE($5, cached_quota_used), quota_checked_at = $6 WHERE id = $7",
            )
            .bind(&enc_cfg)
            .bind(&vault_id)
            .bind(&email)
            .bind(quota_limit)
            .bind(quota_usage)
            .bind(now)
            .bind(ex.id as i32)
            .execute(p)
            .await;
            }
        }
    } else {
        let count = accounts.len() as i64;
        let label = format!("Google Drive #{}", count + 1);
        let disp_email = email.unwrap_or_else(|| format!("Google Account #{}", count + 1));
        match &state.db {
            DbPool::Sqlite(p) => {
                let _ = sqlx::query(
                "INSERT INTO storage_accounts (family_id, provider, external_account_id, email, label, vault_folder_id, config, status, priority, user_id, cached_quota_total, cached_quota_used, quota_checked_at, created_at)
                 VALUES (?, 'google', ?, ?, ?, ?, ?, 'active', ?, ?, ?, ?, ?, ?)",
            )
            .bind(&family.id)
            .bind(&ext_id)
            .bind(&disp_email)
            .bind(&label)
            .bind(&vault_id)
            .bind(&enc_cfg)
            .bind(count)
            .bind(claims.user_id)
            .bind(quota_limit)
            .bind(quota_usage)
            .bind(now)
            .bind(now)
            .execute(p)
            .await;
            }
            DbPool::Postgres(p) => {
                let _ = sqlx::query(
                "INSERT INTO storage_accounts (family_id, provider, external_account_id, email, label, vault_folder_id, config, status, priority, user_id, cached_quota_total, cached_quota_used, quota_checked_at, created_at)
                 VALUES ($1, 'google', $2, $3, $4, $5, $6, 'active', $7, $8, $9, $10, $11, $12)",
            )
            .bind(&family.id)
            .bind(&ext_id)
            .bind(&disp_email)
            .bind(&label)
            .bind(&vault_id)
            .bind(&enc_cfg)
            .bind(count as i32)
            .bind(claims.user_id as i32)
            .bind(quota_limit)
            .bind(quota_usage)
            .bind(now)
            .bind(now)
            .execute(p)
            .await;
            }
        }
    }

    match &state.db {
        DbPool::Sqlite(p) => {
            let _ = sqlx::query("UPDATE families SET storage_provider = 'google', vault_folder_id = ?, storage_config = ? WHERE id = ?")
                .bind(&vault_id)
                .bind(&enc_cfg)
                .bind(&family.id)
                .execute(p)
                .await;
        }
        DbPool::Postgres(p) => {
            let _ = sqlx::query("UPDATE families SET storage_provider = 'google', vault_folder_id = $1, storage_config = $2 WHERE id = $3")
                .bind(&vault_id)
                .bind(&enc_cfg)
                .bind(&family.id)
                .execute(p)
                .await;
        }
    }

    state.caches.invalidate_family(&family.id);

    Redirect::temporary(&format!("{fe_base}/?google_auth=success#/storage"))
}

pub async fn update_storage_mode(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<StorageModeUpdate>,
) -> AppResult<Json<Value>> {
    let user = require_admin(&state, &headers).await?;
    let family_id = user
        .family_id
        .as_deref()
        .ok_or_else(|| AppError::not_found("Family record not found"))?;
    let family = get_family_by_id(&state.db, family_id)
        .await?
        .ok_or_else(|| AppError::not_found("Family record not found"))?;

    let provider = req.storage_provider.as_str();
    if !matches!(provider, "local" | "google") {
        return Err(AppError::bad_request("Invalid storage provider"));
    }
    let active_accts = list_storage_accounts(&state.db, family_id, true).await?;
    if provider == "google" && active_accts.is_empty() && family.storage_config_raw.is_none() {
        return Err(AppError::bad_request(
            "Google Drive must be connected before setting as active provider",
        ));
    }

    match &state.db {
        DbPool::Sqlite(p) => {
            sqlx::query("UPDATE families SET storage_provider = ? WHERE id = ?")
                .bind(provider)
                .bind(family_id)
                .execute(p)
                .await?;
        }
        DbPool::Postgres(p) => {
            sqlx::query("UPDATE families SET storage_provider = $1 WHERE id = $2")
                .bind(provider)
                .bind(family_id)
                .execute(p)
                .await?;
        }
    }

    state.caches.invalidate_family(family_id);

    get_storage_config(State(state), headers).await
}

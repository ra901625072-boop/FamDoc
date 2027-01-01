//! Auth extractors matching `backend/auth.py` exactly:
//! - `session` vs `file_preview` scope validation
//! - `revoked_tokens` table check
//! - Persistent `user_sessions` validation by `sid` (multi-device; never expires until logout)
//! - Legacy fallback: concurrent `web` (`current_token_jti`) vs `mobile` (`mobile_token_jti`) when `sid` is absent
//! - `?token=` query parameter priority on preview/download endpoints
//! - `file_preview` path `file_id` binding check
//! - Admin RBAC check (`family_members.role == 'admin'`, allowing unassigned admin for `/family/setup`)

use crate::crypto::decode_token;
use crate::db::models::UserRow;
use crate::db::repo::{
    get_user_by_id, get_user_membership_role, is_session_active, is_token_revoked,
    resolve_active_family_and_role,
};
use crate::db::DbPool;
use crate::error::AppError;
use crate::state::AppState;
use axum::http::HeaderMap;

pub fn detect_client_type(headers: &HeaderMap) -> &'static str {
    let x_client = headers
        .get("x-client-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let ua = headers
        .get("user-agent")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();
    if x_client == "mobile" || ua.contains("okhttp") {
        "mobile"
    } else {
        "web"
    }
}

pub fn extract_bearer_token(headers: &HeaderMap) -> Option<String> {
    let val = headers.get("authorization")?.to_str().ok()?.trim();
    if let Some(tok) = val
        .strip_prefix("Bearer ")
        .or_else(|| val.strip_prefix("bearer "))
    {
        Some(tok.trim().to_string())
    } else if !val.is_empty() {
        Some(val.to_string())
    } else {
        None
    }
}

pub async fn authenticate_with_scopes(
    state: &AppState,
    raw_token: Option<&str>,
    allowed_scopes: &[&str],
    expected_file_id: Option<i64>,
) -> Result<UserRow, AppError> {
    let mut act_token = raw_token.ok_or_else(AppError::credentials)?.trim();
    if let Some(stripped) = act_token.strip_prefix("Bearer ") {
        act_token = stripped.trim();
    }
    if act_token.is_empty() {
        return Err(AppError::credentials());
    }

    let claims = decode_token(
        act_token,
        &state.config.jwt_secret,
        &state.config.jwt_algorithm,
    )
    .map_err(|_| AppError::credentials())?;

    if let Some(ref jti) = claims.jti {
        if is_token_revoked(&state.db, jti).await.unwrap_or(false) {
            return Err(AppError::credentials());
        }
    }

    let scope = match claims.scope.as_deref() {
        Some(s) => s,
        None if claims.file_id.is_some() => "file_preview",
        None => "session",
    };

    if !allowed_scopes.contains(&scope) {
        return Err(AppError::forbidden(
            "Not enough permissions (invalid token scope)",
        ));
    }

    if scope == "file_preview" {
        if let Some(path_fid) = expected_file_id {
            if claims.file_id != Some(path_fid) {
                return Err(AppError::forbidden(
                    "Token is not authorized for this file ID",
                ));
            }
        }
    }

    let user_id = claims
        .user_id
        .or(claims.id)
        .ok_or_else(AppError::credentials)?;

    if scope == "session" && claims.sub.is_none() {
        return Err(AppError::credentials());
    }

    let mut user = get_user_by_id(&state.db, user_id)
        .await?
        .ok_or_else(AppError::credentials)?;

    if scope == "session" {
        let mut active_fam_pref: Option<String> = None;
        if let Some(ref sid) = claims.sid {
            // Persistent multi-device session: valid until explicitly revoked
            // (logout, password reset, or final member removal).
            let Some(sess_active_family) = is_session_active(&state.db, sid, user.id)
                .await
                .unwrap_or(None)
            else {
                return Err(AppError::credentials());
            };
            active_fam_pref = sess_active_family;
        } else {
            // Legacy JWT without `sid`: preserve backward compatibility
            let client_type = claims.client_type.as_deref().unwrap_or("web");
            if client_type == "mobile" {
                if let Some(ref active_jti) = user.mobile_token_jti {
                    if claims.jti.as_deref() != Some(active_jti.as_str()) {
                        return Err(AppError::credentials());
                    }
                }
            } else if let Some(ref active_jti) = user.current_token_jti {
                if claims.jti.as_deref() != Some(active_jti.as_str()) {
                    return Err(AppError::credentials());
                }
            }
        }
        resolve_active_family_and_role(&state.db, &mut user, active_fam_pref.as_deref()).await?;
    } else if scope == "file_preview" {
        // File preview tokens optionally pin to the family active when minted;
        // membership is always re-verified so revoked members immediately lose access.
        if let Some(ref fam_id) = claims.family_id {
            if let Some(role) = get_user_membership_role(&state.db, fam_id, user.id).await? {
                user.family_id = Some(fam_id.clone());
                user.role = role;
            } else {
                return Err(AppError::forbidden(
                    "You are no longer a member of this family vault.",
                ));
            }
        } else {
            resolve_active_family_and_role(&state.db, &mut user, None).await?;
        }
    }

    Ok(user)
}

pub async fn require_session(state: &AppState, headers: &HeaderMap) -> Result<UserRow, AppError> {
    let tok = extract_bearer_token(headers);
    authenticate_with_scopes(state, tok.as_deref(), &["session"], None).await
}

/// Preview/download auth: `?token=` query parameter takes strict priority over `Authorization`.
pub async fn require_session_or_preview(
    state: &AppState,
    headers: &HeaderMap,
    query_token: Option<&str>,
    file_id: i64,
) -> Result<UserRow, AppError> {
    if let Some(qt) = query_token.filter(|s| !s.is_empty()) {
        return authenticate_with_scopes(
            state,
            Some(qt),
            &["session", "file_preview"],
            Some(file_id),
        )
        .await;
    }
    let tok = extract_bearer_token(headers);
    authenticate_with_scopes(
        state,
        tok.as_deref(),
        &["session", "file_preview"],
        Some(file_id),
    )
    .await
}

pub async fn require_admin(state: &AppState, headers: &HeaderMap) -> Result<UserRow, AppError> {
    let user = require_session(state, headers).await?;
    if user.role == "admin" && user.family_id.is_none() {
        return Ok(user);
    }
    let Some(ref fam_id) = user.family_id else {
        return Err(AppError::forbidden(
            "Operation restricted to family administrator",
        ));
    };
    let role = get_membership_role(&state.db, fam_id, user.id).await?;
    if role.as_deref() != Some("admin") {
        return Err(AppError::forbidden(
            "Operation restricted to family administrator",
        ));
    }
    Ok(user)
}

pub async fn get_membership_role(
    pool: &DbPool,
    family_id: &str,
    user_id: i64,
) -> Result<Option<String>, sqlx::Error> {
    get_user_membership_role(pool, family_id, user_id).await
}

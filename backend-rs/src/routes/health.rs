use crate::crypto::constant_time_eq;
use crate::error::{AppError, AppResult};
use crate::middleware::auth::extract_bearer_token;
use crate::services::cleanup::purge_old_recycle_bin_items;
use crate::state::AppState;
use axum::extract::State;
use axum::http::HeaderMap;
use axum::Json;
use serde_json::{json, Value};

pub async fn health_check(State(state): State<AppState>) -> Json<Value> {
    Json(json!({
        "status": "ok",
        "db_mode": state.current_db_mode()
    }))
}

pub async fn read_root() -> Json<Value> {
    Json(json!({
        "status": "online",
        "message": "FamDoc API Backend is running. Frontend is hosted separately on Vercel."
    }))
}

/// Fail-closed constant-time internal API secret verification (fixes cleanup-retention gap).
fn verify_internal_secret(state: &AppState, headers: &HeaderMap) -> AppResult<()> {
    let Some(expected) = state.config.internal_api_secret.as_deref() else {
        return Err(AppError::forbidden("INTERNAL_API_SECRET is not configured"));
    };
    let provided = extract_bearer_token(headers).unwrap_or_default();
    if !constant_time_eq(&provided, expected) {
        return Err(AppError::forbidden("Unauthorized internal call"));
    }
    Ok(())
}

pub async fn get_db_ha_status(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> AppResult<Json<Value>> {
    verify_internal_secret(&state, &headers)?;
    Ok(Json(state.ha.status_snapshot()))
}

pub async fn trigger_db_backup(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> AppResult<Json<Value>> {
    verify_internal_secret(&state, &headers)?;
    Ok(Json(state.ha.run_backup_cycle(true).await))
}

pub async fn trigger_db_failback(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> AppResult<Json<Value>> {
    verify_internal_secret(&state, &headers)?;
    Ok(Json(state.ha.attempt_failback().await))
}

pub async fn trigger_retention_cleanup(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> AppResult<Json<Value>> {
    verify_internal_secret(&state, &headers)?;
    purge_old_recycle_bin_items(&state.db, &state.storage, 30).await;
    Ok(Json(json!({
        "status": "ok",
        "message": "Retention cleanup completed successfully"
    })))
}

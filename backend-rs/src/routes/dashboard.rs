use crate::db::repo::{
    compute_family_storage_summary, get_family_by_id, get_shared_file_ids, list_storage_accounts,
    map_file_pg, map_file_sq, pg_dt, pg_i64, pg_opt_i64, serialize_file_value, sq_dt,
};
use crate::db::DbPool;
use crate::error::AppResult;
use crate::middleware::auth::require_session;
use crate::routes::files::attach_preview_tokens;
use crate::state::AppState;
use axum::extract::State;
use axum::http::HeaderMap;
use axum::Json;
use serde_json::{json, Value};
use sqlx::Row;

pub async fn get_dashboard_stats(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> AppResult<Json<Value>> {
    let user = require_session(&state, &headers).await?;
    let Some(family_id) = user.family_id.as_deref() else {
        return Ok(Json(json!({
            "total_files": 0,
            "total_folders": 0,
            "total_size_bytes": 0,
            "total_members": 1,
            "storage_provider": "local",
            "recent_uploads": [],
            "recent_activity": [],
        })));
    };

    let cache_key = format!("stats:{family_id}");
    if let Some(mut cached) = state.caches.dashboard.get(&cache_key) {
        // Mint fresh per-caller preview_tokens on cached recent_uploads
        if let Some(ru) = cached.get("recent_uploads").cloned() {
            let signed = attach_preview_tokens(&state, &ru, user.id);
            if let Some(obj) = cached.as_object_mut() {
                obj.insert("recent_uploads".to_string(), signed);
            }
        }
        return Ok(Json(cached));
    }

    let (total_files, total_folders, total_members): (i64, i64, i64) = match &state.db {
        DbPool::Sqlite(p) => {
            let fi = sqlx::query_scalar(
                "SELECT COUNT(*) FROM files WHERE family_id = ? AND deleted_at IS NULL",
            )
            .bind(family_id)
            .fetch_one(p)
            .await?;
            let fo = sqlx::query_scalar(
                "SELECT COUNT(*) FROM folders WHERE family_id = ? AND deleted_at IS NULL",
            )
            .bind(family_id)
            .fetch_one(p)
            .await?;
            let m = sqlx::query_scalar("SELECT COUNT(*) FROM family_members WHERE family_id = ?")
                .bind(family_id)
                .fetch_one(p)
                .await?;
            (fi, fo, m)
        }
        DbPool::Postgres(p) => {
            let fi = sqlx::query_scalar(
                "SELECT CAST(COUNT(*) AS BIGINT) FROM files WHERE family_id = $1 AND deleted_at IS NULL",
            )
            .bind(family_id)
            .fetch_one(p)
            .await?;
            let fo = sqlx::query_scalar(
                "SELECT CAST(COUNT(*) AS BIGINT) FROM folders WHERE family_id = $1 AND deleted_at IS NULL",
            )
            .bind(family_id)
            .fetch_one(p)
            .await?;
            let m = sqlx::query_scalar(
                "SELECT CAST(COUNT(*) AS BIGINT) FROM family_members WHERE family_id = $1",
            )
            .bind(family_id)
            .fetch_one(p)
            .await?;
            (fi, fo, m)
        }
    };

    let family = get_family_by_id(&state.db, family_id).await?;
    let storage_provider = family
        .as_ref()
        .and_then(|f| f.storage_provider.as_deref())
        .unwrap_or("none")
        .to_string();

    let (
        total_size_bytes,
        storage_quota_bytes,
        storage_available_bytes,
        storage_raw_capacity_bytes,
        storage_drive_used_bytes,
        storage_other_used_bytes,
        storage_has_unlimited,
        storage_uses_pooled_drives,
    ) = if let Some(ref fam) = family {
        let active_accts = list_storage_accounts(&state.db, family_id, true).await?;
        let s = compute_family_storage_summary(&state.db, fam, &active_accts).await?;
        (
            s.famdoc_used_bytes,
            s.effective_capacity_bytes,
            s.available_bytes,
            s.raw_capacity_bytes,
            s.drive_used_bytes,
            s.other_used_bytes,
            s.has_unlimited_account,
            s.uses_pooled_drives,
        )
    } else {
        (0, 524_288_000, 524_288_000, 524_288_000, 0, 0, false, false)
    };

    let shared_ids = get_shared_file_ids(&state.db, family_id).await?;
    let recent_uploads_raw: Vec<Value> = match &state.db {
        DbPool::Sqlite(p) => sqlx::query(
            "SELECT f.*, u.email AS uploader_email FROM files f LEFT JOIN users u ON u.id = f.uploader_id
             WHERE f.family_id = ? AND f.deleted_at IS NULL ORDER BY f.upload_date DESC LIMIT 5",
        )
        .bind(family_id)
        .fetch_all(p)
        .await?
        .iter()
        .map(map_file_sq)
        .map(|f| serialize_file_value(&f, shared_ids.contains(&f.id), None))
        .collect(),
        DbPool::Postgres(p) => sqlx::query(
            "SELECT f.*, u.email AS uploader_email FROM files f LEFT JOIN users u ON u.id = f.uploader_id
             WHERE f.family_id = $1 AND f.deleted_at IS NULL ORDER BY f.upload_date DESC LIMIT 5",
        )
        .bind(family_id)
        .fetch_all(p)
        .await?
        .iter()
        .map(map_file_pg)
        .map(|f| serialize_file_value(&f, shared_ids.contains(&f.id), None))
        .collect(),
    };

    let recent_activity: Vec<Value> = match &state.db {
        DbPool::Sqlite(p) => sqlx::query(
            "SELECT al.id, al.action, al.timestamp, al.user_id, al.ip_address, al.details,
                    u.email AS user_email, u.username
             FROM audit_logs al LEFT JOIN users u ON u.id = al.user_id
             WHERE al.family_id = ? ORDER BY al.timestamp DESC LIMIT 10",
        )
        .bind(family_id)
        .fetch_all(p)
        .await?
        .into_iter()
        .map(|r| {
            json!({
                "id": r.get::<i64, _>("id"),
                "action": r.get::<String, _>("action"),
                "timestamp": sq_dt(&r, "timestamp"),
                "user_id": r.try_get::<Option<i64>, _>("user_id").ok().flatten(),
                "user_email": r.try_get::<Option<String>, _>("user_email").ok().flatten(),
                "username": r.try_get::<Option<String>, _>("username").ok().flatten(),
                "ip_address": r.try_get::<Option<String>, _>("ip_address").ok().flatten(),
                "details": r.try_get::<Option<String>, _>("details").ok().flatten(),
            })
        })
        .collect(),
        DbPool::Postgres(p) => sqlx::query(
            "SELECT al.id, al.action, al.timestamp, al.user_id, al.ip_address, al.details,
                    u.email AS user_email, u.username
             FROM audit_logs al LEFT JOIN users u ON u.id = al.user_id
             WHERE al.family_id = $1 ORDER BY al.timestamp DESC LIMIT 10",
        )
        .bind(family_id)
        .fetch_all(p)
        .await?
        .into_iter()
        .map(|r| {
            json!({
                "id": pg_i64(&r, "id"),
                "action": r.get::<String, _>("action"),
                "timestamp": pg_dt(&r, "timestamp"),
                "user_id": pg_opt_i64(&r, "user_id"),
                "user_email": r.try_get::<Option<String>, _>("user_email").ok().flatten(),
                "username": r.try_get::<Option<String>, _>("username").ok().flatten(),
                "ip_address": r.try_get::<Option<String>, _>("ip_address").ok().flatten(),
                "details": r.try_get::<Option<String>, _>("details").ok().flatten(),
            })
        })
        .collect(),
    };

    // SQL-level category aggregation instead of loading every file row into RAM
    let agg_sql_sqlite = "SELECT
        CASE
          WHEN LOWER(file_type) LIKE '%video%' OR LOWER(filename) LIKE '%.mp4' OR LOWER(filename) LIKE '%.m4v' OR LOWER(filename) LIKE '%.webm' OR LOWER(filename) LIKE '%.mkv' OR LOWER(filename) LIKE '%.mov' OR LOWER(filename) LIKE '%.qt' OR LOWER(filename) LIKE '%.avi' OR LOWER(filename) LIKE '%.wmv' OR LOWER(filename) LIKE '%.flv' OR LOWER(filename) LIKE '%.3gp' OR LOWER(filename) LIKE '%.ts' OR LOWER(filename) LIKE '%.ogv' OR LOWER(filename) LIKE '%.vob' OR LOWER(filename) LIKE '%.asf' OR LOWER(filename) LIKE '%.rm' OR LOWER(filename) LIKE '%.rmvb' THEN 'video'
          WHEN LOWER(file_type) LIKE '%pdf%' OR LOWER(filename) LIKE '%.pdf' THEN 'pdf'
          WHEN LOWER(file_type) LIKE '%image%' OR LOWER(filename) LIKE '%.jpg' OR LOWER(filename) LIKE '%.jpeg' OR LOWER(filename) LIKE '%.png' OR LOWER(filename) LIKE '%.gif' OR LOWER(filename) LIKE '%.webp' OR LOWER(filename) LIKE '%.svg' THEN 'image'
          WHEN LOWER(file_type) LIKE '%word%' OR LOWER(file_type) LIKE '%officedocument.wordprocessingml%' OR LOWER(filename) LIKE '%.doc' OR LOWER(filename) LIKE '%.docx' THEN 'document'
          WHEN LOWER(file_type) LIKE '%excel%' OR LOWER(file_type) LIKE '%spreadsheet%' OR LOWER(file_type) LIKE '%officedocument.spreadsheetml%' OR LOWER(filename) LIKE '%.xls' OR LOWER(filename) LIKE '%.xlsx' OR LOWER(filename) LIKE '%.csv' THEN 'sheet'
          WHEN LOWER(file_type) LIKE '%text%' OR LOWER(file_type) LIKE '%markdown%' OR LOWER(filename) LIKE '%.txt' OR LOWER(filename) LIKE '%.md' OR LOWER(filename) LIKE '%.rtf' THEN 'text'
          ELSE 'other'
        END AS cat,
        COUNT(*) AS cnt,
        COALESCE(SUM(size_bytes), 0) AS total
      FROM files WHERE family_id = ? AND deleted_at IS NULL GROUP BY cat";

    let mut breakdown = json!({
        "video":    { "size": 0, "count": 0 },
        "image":    { "size": 0, "count": 0 },
        "pdf":      { "size": 0, "count": 0 },
        "document": { "size": 0, "count": 0 },
        "sheet":    { "size": 0, "count": 0 },
        "text":     { "size": 0, "count": 0 },
        "other":    { "size": 0, "count": 0 },
    });

    match &state.db {
        DbPool::Sqlite(p) => {
            let rows = sqlx::query(agg_sql_sqlite)
                .bind(family_id)
                .fetch_all(p)
                .await?;
            for r in rows {
                let cat: String = r.get("cat");
                let cnt: i64 = r.try_get("cnt").unwrap_or(0);
                let total: i64 = r.try_get("total").unwrap_or(0);
                breakdown[cat] = json!({ "size": total, "count": cnt });
            }
        }
        DbPool::Postgres(p) => {
            let pg_sql = agg_sql_sqlite
                .replace("?", "$1")
                .replace("COUNT(*) AS cnt", "CAST(COUNT(*) AS BIGINT) AS cnt")
                .replace(
                    "COALESCE(SUM(size_bytes), 0) AS total",
                    "CAST(COALESCE(SUM(size_bytes), 0) AS BIGINT) AS total",
                );
            let rows = sqlx::query(&pg_sql).bind(family_id).fetch_all(p).await?;
            for r in rows {
                let cat: String = r.get("cat");
                let cnt: i64 = r.try_get("cnt").unwrap_or(0);
                let total: i64 = r.try_get("total").unwrap_or(0);
                breakdown[cat] = json!({ "size": total, "count": cnt });
            }
        }
    }

    let mut result = json!({
        "total_files": total_files,
        "total_folders": total_folders,
        "total_size_bytes": total_size_bytes,
        "total_members": total_members,
        "storage_provider": storage_provider,
        "recent_uploads": recent_uploads_raw,
        "recent_activity": recent_activity,
        "storage_quota_bytes": storage_quota_bytes,
        "storage_available_bytes": storage_available_bytes,
        "storage_raw_capacity_bytes": storage_raw_capacity_bytes,
        "storage_drive_used_bytes": storage_drive_used_bytes,
        "storage_other_used_bytes": storage_other_used_bytes,
        "storage_has_unlimited": storage_has_unlimited,
        "storage_uses_pooled_drives": storage_uses_pooled_drives,
        "storage_breakdown": breakdown,
    });

    state.caches.dashboard.set(cache_key, result.clone());
    let signed = attach_preview_tokens(&state, &result["recent_uploads"], user.id);
    if let Some(obj) = result.as_object_mut() {
        obj.insert("recent_uploads".to_string(), signed);
    }
    Ok(Json(result))
}

use crate::db::models::{parse_db_timestamp, FileRow};
use crate::db::repo::{get_shared_file_ids, map_file_pg, map_file_sq, serialize_file_value};
use crate::db::DbPool;
use crate::error::AppResult;
use crate::middleware::auth::require_session;
use crate::routes::files::attach_preview_tokens;
use crate::state::AppState;
use axum::extract::{Query, State};
use axum::http::HeaderMap;
use axum::Json;
use serde::Deserialize;
use serde_json::Value;

#[derive(Debug, Deserialize)]
pub struct SearchQuery {
    pub query: Option<String>,
    pub file_type: Option<String>,
    pub folder_id: Option<i64>,
    pub uploader_id: Option<i64>,
    pub start_date: Option<String>,
    pub end_date: Option<String>,
}

pub async fn search_files(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<SearchQuery>,
) -> AppResult<Json<Value>> {
    let user = require_session(&state, &headers).await?;
    let Some(family_id) = user.family_id.as_deref() else {
        return Ok(Json(Value::Array(vec![])));
    };

    let cache_key = format!(
        "search:{family_id}:{:?}:{:?}:{:?}:{:?}:{:?}:{:?}",
        q.query, q.file_type, q.folder_id, q.uploader_id, q.start_date, q.end_date
    );
    if let Some(cached) = state.caches.search.get(&cache_key) {
        return Ok(Json(attach_preview_tokens(&state, &cached, user.id)));
    }

    // Load active family files (ordered newest first) and apply safe parameterized filters
    // in memory for SQLite/PG case-consistency parity without SQL string interpolation.
    let mut files: Vec<FileRow> = match &state.db {
        DbPool::Sqlite(p) => sqlx::query(
            "SELECT f.*, u.email AS uploader_email FROM files f LEFT JOIN users u ON u.id = f.uploader_id
             WHERE f.family_id = ? AND f.deleted_at IS NULL ORDER BY f.upload_date DESC",
        )
        .bind(family_id)
        .fetch_all(p)
        .await?
        .iter()
        .map(map_file_sq)
        .collect(),
        DbPool::Postgres(p) => sqlx::query(
            "SELECT f.*, u.email AS uploader_email FROM files f LEFT JOIN users u ON u.id = f.uploader_id
             WHERE f.family_id = $1 AND f.deleted_at IS NULL ORDER BY f.upload_date DESC",
        )
        .bind(family_id)
        .fetch_all(p)
        .await?
        .iter()
        .map(map_file_pg)
        .collect(),
    };

    if let Some(text) = q.query.as_deref().filter(|s| !s.is_empty()) {
        let needle = text.to_ascii_lowercase();
        files.retain(|f| f.filename.to_ascii_lowercase().contains(&needle));
    }

    if let Some(ft_raw) = q.file_type.as_deref().filter(|s| !s.is_empty()) {
        let ft = ft_raw.to_ascii_lowercase();
        files.retain(|f| {
            let mime = f.file_type.to_ascii_lowercase();
            let name = f.filename.to_ascii_lowercase();
            match ft.as_str() {
                "pdf" => mime.contains("pdf"),
                "video" => {
                    mime.contains("video")
                        || [
                            ".mp4", ".mkv", ".mov", ".webm", ".avi", ".wmv", ".flv", ".3gp", ".ts",
                            ".ogv", ".m4v",
                        ]
                        .iter()
                        .any(|ext| name.ends_with(ext))
                }
                "image" => {
                    mime.contains("image")
                        || mime.contains("png")
                        || mime.contains("jpeg")
                        || mime.contains("jpg")
                }
                "document" => {
                    mime.contains("word") || mime.contains("officedocument") || mime.contains("pdf")
                }
                "text" => mime.contains("text"),
                other => mime.contains(other),
            }
        });
    }

    if let Some(fid) = q.folder_id {
        files.retain(|f| f.folder_id == Some(fid));
    }
    if let Some(uid) = q.uploader_id {
        files.retain(|f| f.uploader_id == Some(uid));
    }
    if let Some(sd) = q.start_date.as_deref().filter(|s| !s.is_empty()) {
        let dt = parse_db_timestamp(sd);
        files.retain(|f| f.upload_date >= dt);
    }
    if let Some(ed) = q.end_date.as_deref().filter(|s| !s.is_empty()) {
        let dt = parse_db_timestamp(ed);
        files.retain(|f| f.upload_date <= dt);
    }

    files.truncate(200);
    let shared_ids = get_shared_file_ids(&state.db, family_id).await?;
    let raw_list = Value::Array(
        files
            .iter()
            .map(|f| serialize_file_value(f, shared_ids.contains(&f.id), None))
            .collect(),
    );

    state.caches.search.set(cache_key, raw_list.clone());
    Ok(Json(attach_preview_tokens(&state, &raw_list, user.id)))
}

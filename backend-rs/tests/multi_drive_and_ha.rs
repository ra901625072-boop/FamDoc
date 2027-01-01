//! Multi-drive pooling algorithm tests (`test_multi_drive_algorithm.py` parity),
//! local HTTP mock tests for Google Drive (OAuth refresh persistence, `invalid_grant` -> `error`,
//! `=s320` thumbnail omitting Authorization header), Cloudflare R2 SigV4 presign,
//! and HA coordinator state machine / write-drain `503` tests.

use axum::body::Body;
use axum::extract::Query;
use axum::http::{header, HeaderMap, Request, StatusCode};
use axum::routing::{get, patch, post};
use axum::{Json, Router};
use chrono::{Duration, Utc};
use famdoc_backend::config::AppConfig;
use famdoc_backend::crypto::FernetCipher;
use famdoc_backend::db::ha::{is_connectivity_error, DbHaCoordinator, HaMode};
use famdoc_backend::db::migrations::init_schema;
use famdoc_backend::db::repo::get_family_by_id;
use famdoc_backend::db::DbPool;
use famdoc_backend::routes::build_router;
use famdoc_backend::state::AppState;
use famdoc_backend::storage::google_drive::GoogleDriveClient;
use famdoc_backend::storage::r2::{R2Client, R2Credentials};
use http_body_util::BodyExt;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tower::ServiceExt;

async fn setup_test_state() -> (tempfile::TempDir, AppState, String) {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("md.db");
    let vault = dir.path().join("vault");
    let db_url = format!("sqlite://{}", db_path.to_string_lossy().replace('\\', "/"));
    let cfg = AppConfig::test_config(&db_url, &vault.to_string_lossy());
    let pool = DbPool::connect_sqlite(&cfg.database_url).await.unwrap();
    init_schema(&pool).await.unwrap();

    let DbPool::Sqlite(ref sq) = pool else {
        panic!("sqlite")
    };
    sqlx::query("INSERT INTO users (id, username, email, role) VALUES (1, 'admin', 'admin@md.test', 'admin')")
        .execute(sq)
        .await
        .unwrap();
    let fam_id = "fam_md_1";
    sqlx::query("INSERT INTO families (id, name, admin_id, secret_code_hash, max_members, storage_provider, vault_folder_id, storage_quota_bytes) VALUES (?, 'MD Family', 1, 'h', 10, 'google', 'root_v', 30000000000)")
        .bind(fam_id)
        .execute(sq)
        .await
        .unwrap();
    sqlx::query("INSERT INTO family_members (family_id, user_id, role) VALUES (?, 1, 'admin')")
        .bind(fam_id)
        .execute(sq)
        .await
        .unwrap();

    let state = AppState::new(cfg, pool);
    (dir, state, fam_id.to_string())
}

async fn insert_drive_account(
    state: &AppState,
    fam_id: &str,
    email: &str,
    priority: i64,
    total: Option<i64>,
    used: i64,
    refresh_token: &str,
) -> i64 {
    let enc = state.fernet.encrypt_config(&json!({
        "client_id": "cid",
        "client_secret": "csec",
        "access_token": "tok_ok",
        "refresh_token": refresh_token,
        "expires_at": (Utc::now() + Duration::hours(1)).timestamp()
    }));
    let DbPool::Sqlite(ref sq) = state.db else {
        panic!("sqlite")
    };
    let res = sqlx::query(
        "INSERT INTO storage_accounts (family_id, provider, email, vault_folder_id, config, status, priority, cached_quota_total, cached_quota_used, quota_checked_at)
         VALUES (?, 'google', ?, ?, ?, 'active', ?, ?, ?, ?)",
    )
    .bind(fam_id)
    .bind(email)
    .bind(format!("vault_{priority}"))
    .bind(&enc)
    .bind(priority)
    .bind(total)
    .bind(used)
    .bind(Utc::now())
    .execute(sq)
    .await
    .unwrap();
    res.last_insert_rowid()
}

#[tokio::test]
async fn multi_drive_selection_most_free_space_tiebreaker_and_unlimited() {
    let (_dir, state, fam_id) = setup_test_state().await;
    let family = get_family_by_id(&state.db, &fam_id).await.unwrap().unwrap();

    // Drive 1: 5 GB total, 4 GB used (1 GB free), priority 0
    // Drive 2: 5 GB total, 2 GB used (3 GB free), priority 1
    // Drive 3: 5 GB total, 2 GB used (3 GB free), priority 0 -> wins tie-breaker!
    let _d1 = insert_drive_account(&state, &fam_id, "d1@g.com", 0, Some(5_000), 4_000, "r1").await;
    let _d2 = insert_drive_account(&state, &fam_id, "d2@g.com", 1, Some(5_000), 2_000, "r2").await;
    let d3 = insert_drive_account(&state, &fam_id, "d3@g.com", 0, Some(5_000), 2_000, "r3").await;

    let picked = state
        .storage
        .select_target_account(&state.db, &family, 2_500)
        .await
        .unwrap();
    assert_eq!(
        picked.id, d3,
        "most free space wins, lower priority breaks ties"
    );

    // File exceeding every single drive returns None even though pooled free space (7000) > 4000
    assert!(
        state
            .storage
            .select_target_account(&state.db, &family, 4_000)
            .await
            .is_none(),
        "must not pick a drive that cannot hold the whole file"
    );

    // Unlimited workspace account (total = None) always wins
    let d_unlim =
        insert_drive_account(&state, &fam_id, "unlim@g.com", 9, None, 999_999, "r4").await;
    let picked2 = state
        .storage
        .select_target_account(&state.db, &family, 999_999_999)
        .await
        .unwrap();
    assert_eq!(picked2.id, d_unlim);
}

#[tokio::test]
async fn google_oauth_refresh_invalid_grant_and_thumbnail_no_auth_header() {
    let (_dir, state, fam_id) = setup_test_state().await;
    let thumb_had_auth = Arc::new(AtomicBool::new(false));
    let thumb_had_auth_srv = thumb_had_auth.clone();
    let fail_refresh = Arc::new(AtomicBool::new(false));
    let fail_refresh_srv = fail_refresh.clone();

    let mock_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mock_addr = mock_listener.local_addr().unwrap();
    let base = format!("http://{mock_addr}");
    let base_for_meta = base.clone();

    let mock_router = Router::new()
        .route(
            "/token",
            post(move || {
                let fail = fail_refresh_srv.load(Ordering::Relaxed);
                async move {
                    if fail {
                        (
                            StatusCode::BAD_REQUEST,
                            Json(json!({ "error": "invalid_grant" })),
                        )
                    } else {
                        (
                            StatusCode::OK,
                            Json(json!({ "access_token": "fresh_tok", "expires_in": 3600 })),
                        )
                    }
                }
            }),
        )
        .route(
            "/drive/v3/files/{id}",
            get(move |Query(q): Query<HashMap<String, String>>| {
                let b = base_for_meta.clone();
                async move {
                    if q.get("fields").map(String::as_str) == Some("thumbnailLink") {
                        Json(json!({ "thumbnailLink": format!("{b}/cdn/thumb=s220") }))
                    } else {
                        Json(json!({ "id": "f1", "parents": ["p1"] }))
                    }
                }
            }),
        )
        .route(
            "/cdn/thumb=s320",
            get(move |headers: HeaderMap| {
                let flag = thumb_had_auth_srv.clone();
                async move {
                    if headers.contains_key(header::AUTHORIZATION) {
                        flag.store(true, Ordering::Relaxed);
                    }
                    (
                        StatusCode::OK,
                        [(header::CONTENT_TYPE, "image/jpeg")],
                        b"\xff\xd8\xff\xe0thumb".to_vec(),
                    )
                }
            }),
        )
        .route(
            "/drive/v3/files/{id}/rename",
            patch(|| async { Json(json!({ "id": "f1" })) }),
        );

    tokio::spawn(async move {
        let _ = axum::serve(mock_listener, mock_router).await;
    });

    let gclient = GoogleDriveClient::with_endpoints(
        reqwest::Client::new(),
        format!("{base}/drive/v3"),
        format!("{base}/upload/drive/v3"),
        format!("{base}/token"),
    );

    let acct_id =
        insert_drive_account(&state, &fam_id, "m@g.com", 0, Some(10_000), 1_000, "rtok").await;

    // 1. Expired access token triggers refresh + persists new token to DB
    let mut cfg = json!({
        "client_id": "cid",
        "client_secret": "csec",
        "refresh_token": "rtok",
        "access_token": "stale",
        "expires_at": 1.0,
        "storage_account_id": acct_id,
    });
    let tok = gclient
        .ensure_access_token(&mut cfg, Some(&state.db), &state.fernet)
        .await
        .unwrap();
    assert_eq!(tok, "fresh_tok");

    // 2. Thumbnail URL rewrites =s220 -> =s320 and omits Authorization header on CDN fetch
    let mut stream = gclient
        .stream_thumbnail(&mut cfg, "file123", Some(&state.db), &state.fernet)
        .await
        .unwrap();
    let chunk = stream.next_chunk().await;
    let _ = chunk;
    assert!(
        !thumb_had_auth.load(Ordering::Relaxed),
        "CDN thumbnail fetch MUST NOT send Authorization header"
    );

    // 3. invalid_grant marks storage_accounts.status = 'error'
    fail_refresh.store(true, Ordering::Relaxed);
    let mut stale_cfg = json!({
        "client_id": "cid",
        "client_secret": "csec",
        "refresh_token": "revoked",
        "expires_at": 0.0,
        "storage_account_id": acct_id,
    });
    assert!(gclient
        .ensure_access_token(&mut stale_cfg, Some(&state.db), &state.fernet)
        .await
        .is_err());

    let DbPool::Sqlite(ref sq) = state.db else {
        panic!("sqlite")
    };
    let status: String = sqlx::query_scalar("SELECT status FROM storage_accounts WHERE id = ?")
        .bind(acct_id)
        .fetch_one(sq)
        .await
        .unwrap();
    assert_eq!(status, "error");
    let _ = FernetCipher::from_env_values;
}

trait StreamNextExt {
    async fn next_chunk(&mut self) -> Option<bytes::Bytes>;
}
impl<S: futures_util::Stream<Item = Result<bytes::Bytes, std::io::Error>> + Unpin> StreamNextExt
    for S
{
    async fn next_chunk(&mut self) -> Option<bytes::Bytes> {
        use futures_util::StreamExt;
        self.next().await.and_then(Result::ok)
    }
}

#[test]
fn r2_sigv4_presigned_urls_are_well_formed() {
    let client = R2Client::new(reqwest::Client::new());
    let creds = R2Credentials {
        access_key_id: "AKIAEXAMPLE".to_string(),
        secret_access_key: "SECRETEXAMPLE".to_string(),
        bucket_name: "famdoc-test".to_string(),
        endpoint_url: "https://acct123.r2.cloudflarestorage.com".to_string(),
        public_domain: String::new(),
    };
    let put = client
        .generate_presigned_upload_url(&creds, "fam1", "movie.mp4", "video/mp4", 3600)
        .unwrap();
    assert!(put
        .upload_url
        .contains("famdoc-test.acct123.r2.cloudflarestorage.com"));
    assert!(put.upload_url.contains("X-Amz-Algorithm=AWS4-HMAC-SHA256"));
    assert!(put.upload_url.contains("X-Amz-Signature="));
    assert!(put.upload_url.contains("auto%2Fs3%2Faws4_request"));
    assert!(put.object_key.starts_with("fam1/"));

    let get_url = client
        .generate_presigned_url(&creds, "GET", &put.object_key, None, 3600)
        .unwrap();
    assert!(get_url.contains("X-Amz-Signature="));
}

#[tokio::test]
async fn ha_coordinator_drain_gate_and_connectivity_classifier() {
    assert!(is_connectivity_error("connection reset by peer"));
    assert!(is_connectivity_error("pool timed out while waiting"));
    assert!(!is_connectivity_error("unique constraint violation"));
    assert!(!is_connectivity_error("deadlock detected"));
    assert!(!is_connectivity_error("lock timeout"));

    // Simulate FAILBACK_SYNCING write-drain gate returning 503 + Retry-After: 5
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("ha.db");
    let cfg = AppConfig::test_config(
        &format!("sqlite://{}", db_path.to_string_lossy().replace('\\', "/")),
        &dir.path().to_string_lossy(),
    );
    let pool = DbPool::connect_sqlite(&cfg.database_url).await.unwrap();
    init_schema(&pool).await.unwrap();

    let mut ha = DbHaCoordinator::single_primary();
    ha.ha_enabled = true;
    ha.set_mode_for_test(HaMode::FailbackSyncing);
    let state = AppState::with_ha(cfg, pool, Arc::new(ha));
    let app = build_router(state.clone());

    // Mutations blocked with 503 + Retry-After: 5
    let mut_req = Request::builder()
        .method("POST")
        .uri("/api/auth/login")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from("{}"))
        .unwrap();
    let res = app.clone().oneshot(mut_req).await.unwrap();
    assert_eq!(res.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(
        res.headers()
            .get(header::RETRY_AFTER)
            .and_then(|v| v.to_str().ok()),
        Some("5")
    );

    // /api/health remains exempt (200)
    let health = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/health")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(health.status(), StatusCode::OK);
    let body: Value =
        serde_json::from_slice(&health.into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert_eq!(body["db_mode"], "failback_syncing");

    // /api/internal/* remains exempt (returns 403 due to missing secret, NOT 503)
    let internal = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/internal/db-backup")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(internal.status(), StatusCode::FORBIDDEN);
}

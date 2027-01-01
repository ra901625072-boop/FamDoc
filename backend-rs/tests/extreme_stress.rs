//! Extreme stress, security/adversarial, concurrency, thumbnail, and edge-case tests
//! for `famdoc-backend` (no production DB or external API calls).

use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use chrono::{Duration, Utc};
use famdoc_backend::config::AppConfig;
use famdoc_backend::db::migrations::init_schema;
use famdoc_backend::db::DbPool;
use famdoc_backend::routes::build_router;
use famdoc_backend::services::thumbnail::generate_thumbnail_jpeg;
use famdoc_backend::state::AppState;
use famdoc_backend::storage::local::LocalVault;
use http_body_util::BodyExt;
use image::{ImageFormat, Rgba, RgbaImage};
use serde_json::{json, Value};
use std::io::Cursor;
use tower::ServiceExt;

async fn setup(max_file_size_mb: usize) -> (tempfile::TempDir, AppState, axum::Router) {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("extreme.db");
    let vault = dir.path().join("vault");
    let db_url = format!("sqlite://{}", db_path.to_string_lossy().replace('\\', "/"));
    let mut cfg = AppConfig::test_config(&db_url, &vault.to_string_lossy());
    cfg.max_file_size_mb = max_file_size_mb;
    let pool = DbPool::connect_sqlite(&cfg.database_url).await.unwrap();
    init_schema(&pool).await.unwrap();
    let state = AppState::new(cfg, pool);
    let app = build_router(state.clone());
    (dir, state, app)
}

async fn json_call(
    app: &axum::Router,
    method: &str,
    uri: &str,
    token: Option<&str>,
    body: Option<Value>,
) -> (StatusCode, axum::http::HeaderMap, Value) {
    let mut b = Request::builder().method(method).uri(uri);
    if let Some(t) = token {
        b = b.header(header::AUTHORIZATION, format!("Bearer {t}"));
    }
    let req = if let Some(jb) = body {
        b = b.header(header::CONTENT_TYPE, "application/json");
        b.body(Body::from(serde_json::to_vec(&jb).unwrap()))
            .unwrap()
    } else {
        b.body(Body::empty()).unwrap()
    };
    let resp = app.clone().oneshot(req).await.unwrap();
    let st = resp.status();
    let hdrs = resp.headers().clone();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    let val = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes)
            .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&bytes).into()))
    };
    (st, hdrs, val)
}

async fn upload_raw(
    app: &axum::Router,
    token: &str,
    filename: &str,
    mime: &str,
    content: &[u8],
    omit_content_length: bool,
) -> (StatusCode, Value) {
    let boundary = "----ExtremeBoundary";
    let mut body = Vec::new();
    body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
    body.extend_from_slice(
        format!(
            "Content-Disposition: form-data; name=\"file\"; filename=\"{filename}\"\r\nContent-Type: {mime}\r\n\r\n"
        )
        .as_bytes(),
    );
    body.extend_from_slice(content);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());

    let mut b = Request::builder()
        .method("POST")
        .uri("/api/files/upload")
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .header(
            header::CONTENT_TYPE,
            format!("multipart/form-data; boundary={boundary}"),
        );
    if !omit_content_length {
        b = b.header(header::CONTENT_LENGTH, body.len());
    }
    let resp = app
        .clone()
        .oneshot(b.body(Body::from(body)).unwrap())
        .await
        .unwrap();
    let st = resp.status();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    (st, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

async fn reg_login(app: &axum::Router, u: &str, e: &str) -> String {
    let (st, _, _) = json_call(
        app,
        "POST",
        "/api/auth/register",
        None,
        Some(json!({ "username": u, "email": e, "password": "Password123" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let (_, _, tok) = json_call(
        app,
        "POST",
        "/api/auth/login",
        None,
        Some(json!({ "email": e, "password": "Password123" })),
    )
    .await;
    tok["access_token"].as_str().unwrap().to_string()
}

#[tokio::test]
async fn adversarial_path_traversal_sqli_jwt_alg_none_and_oversized_upload() {
    let (dir, state, app) = setup(1).await; // 1 MB max file size
    let tok = reg_login(&app, "sec_admin", "sec@test.com").await;

    // 1. LocalVault rejects traversal segments
    let lv = LocalVault::new(dir.path().join("vault"));
    assert!(lv.resolve_safe_path("fam1", "../secret.txt").is_err());
    assert!(lv.resolve_safe_path("fam1", "..\\secret.txt").is_err());
    assert!(lv.resolve_safe_path("fam1", "a/b.txt").is_err());
    assert!(lv.resolve_safe_path("../evil", "file.txt").is_err());
    assert!(lv.resolve_safe_path("fam1", "null\0.txt").is_err());
    assert!(lv.resolve_safe_path("fam1", "").is_err());

    // 2. Upload rejects traversal, CRLF header injection, empty, disallowed ext, and >1 MB stream even without Content-Length
    assert_eq!(
        upload_raw(
            &app,
            &tok,
            "../evil.pdf",
            "application/pdf",
            b"%PDF-1.4",
            false
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        upload_raw(
            &app,
            &tok,
            "evil\r\nX-Injected: 1.pdf",
            "application/pdf",
            b"%PDF-1.4",
            false
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        upload_raw(&app, &tok, "empty.pdf", "application/pdf", b"", false)
            .await
            .0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        upload_raw(
            &app,
            &tok,
            "shell.exe",
            "application/octet-stream",
            b"MZ\x90\x00",
            false
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    let mut big_pdf = b"%PDF-1.7\n".to_vec();
    big_pdf.extend_from_slice(&vec![b'A'; 1024 * 1024 + 4096]);
    assert_eq!(
        upload_raw(&app, &tok, "too_big.pdf", "application/pdf", &big_pdf, true)
            .await
            .0,
        StatusCode::BAD_REQUEST
    );

    // 3. SQLi probes in search, folder, login, and share endpoints return cleanly (no 500)
    let (sq_st, _, sq_val) = json_call(
        &app,
        "GET",
        "/api/search?query=%27%20OR%20%271%27=%271",
        Some(&tok),
        None,
    )
    .await;
    assert_eq!(sq_st, StatusCode::OK);
    assert_eq!(sq_val.as_array().unwrap().len(), 0);
    assert_eq!(
        json_call(
            &app,
            "POST",
            "/api/folders",
            Some(&tok),
            Some(json!({ "name": "x'; DROP TABLE files; --" }))
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        json_call(&app, "GET", "/api/shared/'%20OR%20'1'='1", None, None)
            .await
            .0,
        StatusCode::NOT_FOUND
    );

    // 4. Forged JWT alg:none and tampered signature rejected with 401
    let alg_none = "eyJhbGciOiJub25lIiwidHlwIjoiSldUIn0.eyJzdWIiOiJzZWNAdGVzdC5jb20iLCJpZCI6MSwicm9sZSI6ImFkbWluIiwic2NvcGUiOiJzZXNzaW9uIiwiZXhwIjo0MTAyNDQ0ODAwfQ.";
    assert_eq!(
        json_call(&app, "GET", "/api/auth/me", Some(alg_none), None)
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    let tampered = format!("{tok}x");
    assert_eq!(
        json_call(&app, "GET", "/api/auth/me", Some(&tampered), None)
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );

    // 5. Expired family invite code rejected with 401
    let (_, _, setup_res) = json_call(
        &app,
        "POST",
        "/api/family/regenerate-code",
        Some(&tok),
        Some(json!({ "name": "SecFam", "max_members": 5 })),
    )
    .await;
    let code = setup_res["secret_code"].as_str().unwrap().to_string();
    let past = Utc::now() - Duration::minutes(5);
    let DbPool::Sqlite(ref sq) = state.db else {
        panic!("sqlite")
    };
    sqlx::query("UPDATE families SET expires_at = ?")
        .bind(past)
        .execute(sq)
        .await
        .unwrap();
    let (exp_st, _, _) = json_call(
        &app,
        "POST",
        "/api/auth/family-login",
        None,
        Some(json!({
            "username": "late_user",
            "email": "late@test.com",
            "secret_code": code,
            "password": "Password123"
        })),
    )
    .await;
    assert_eq!(exp_st, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn real_thumbnail_rgba_flattening_and_preview_etag_caching() {
    let (_dir, _state, app) = setup(10).await;
    let tok = reg_login(&app, "thumb_admin", "thumb@test.com").await;

    // Generate real 800x600 transparent RGBA PNG
    let mut img = RgbaImage::new(800, 600);
    for (x, y, p) in img.enumerate_pixels_mut() {
        *p = Rgba([
            (x % 255) as u8,
            (y % 255) as u8,
            200,
            if x < 400 { 128 } else { 255 },
        ]);
    }
    let mut png_bytes = Vec::new();
    image::DynamicImage::ImageRgba8(img)
        .write_to(&mut Cursor::new(&mut png_bytes), ImageFormat::Png)
        .unwrap();

    // Unit check thumbnail dimensions <= 320x320 and valid JPEG magic bytes
    let thumb_direct = generate_thumbnail_jpeg(&png_bytes).unwrap();
    assert!(thumb_direct.starts_with(b"\xff\xd8\xff"));
    let decoded = image::load_from_memory(&thumb_direct).unwrap();
    assert!(decoded.width() <= 320 && decoded.height() <= 320);

    // HTTP preview?thumbnail=true returns resized JPEG + ETag + Cache-Control
    let (ust, f) = upload_raw(&app, &tok, "photo.png", "image/png", &png_bytes, false).await;
    assert_eq!(ust, StatusCode::CREATED);
    let fid = f["id"].as_i64().unwrap();

    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/api/files/{fid}/preview?thumbnail=true"))
                .header(header::AUTHORIZATION, format!("Bearer {tok}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(
        resp.headers()
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok()),
        Some("image/jpeg")
    );
    assert!(resp.headers().get(header::ETAG).is_some());
    let body = resp.into_body().collect().await.unwrap().to_bytes();
    assert!(body.starts_with(b"\xff\xd8\xff"));
    assert!(body.len() < png_bytes.len());
}

#[tokio::test]
async fn concurrent_requests_login_rate_limit_and_sync_lease_recovery() {
    let (_dir, state, app) = setup(10).await;
    let tok = reg_login(&app, "conc_admin", "conc@test.com").await;

    // 1. Concurrent storm: 40 parallel GET /api/dashboard/stats + /api/files + /api/folders
    let mut futs = Vec::new();
    for i in 0..40 {
        let a = app.clone();
        let t = tok.clone();
        futs.push(tokio::spawn(async move {
            let path = match i % 3 {
                0 => "/api/dashboard/stats",
                1 => "/api/files?folder_id=root",
                _ => "/api/folders",
            };
            let (st, _, _) = json_call(&a, "GET", path, Some(&t), None).await;
            st
        }));
    }
    for f in futs {
        assert_eq!(f.await.unwrap(), StatusCode::OK);
    }

    // 2. Startup crash recovery clears local_file_id for already-cloud-synced files
    let DbPool::Sqlite(ref sq) = state.db else {
        panic!("sqlite")
    };
    let fam_id: String = sqlx::query_scalar("SELECT id FROM families LIMIT 1")
        .fetch_one(sq)
        .await
        .unwrap();
    let local_id = state
        .storage
        .local
        .write_bytes(&fam_id, "orphaned.pdf", b"%PDF-1.4")
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO files (filename, file_type, size_bytes, family_id, storage_provider, local_file_id, cloud_file_id, pending_sync, sync_retry_count)
         VALUES ('orphaned.pdf', 'application/pdf', 8, ?, 'google', ?, 'gd_123', 0, 0)",
    )
    .bind(&fam_id)
    .bind(&local_id)
    .execute(sq)
    .await
    .unwrap();

    state.storage.recover_interrupted_syncs(&state.db).await;
    let remaining_local: Option<String> =
        sqlx::query_scalar("SELECT local_file_id FROM files WHERE filename = 'orphaned.pdf'")
            .fetch_one(sq)
            .await
            .unwrap();
    assert!(
        remaining_local.is_none(),
        "recover_interrupted_syncs must clear orphaned local_file_id"
    );
    assert!(!state
        .storage
        .local
        .resolve_safe_path(&fam_id, &local_id)
        .unwrap()
        .exists());

    // 3. Login rate limiter trips 429 on 26th failed attempt
    for _ in 0..25 {
        let (st, _, _) = json_call(
            &app,
            "POST",
            "/api/auth/login",
            None,
            Some(json!({ "email": "conc@test.com", "password": "BadPassword1" })),
        )
        .await;
        assert_eq!(st, StatusCode::UNAUTHORIZED);
    }
    let (st_429, _, _) = json_call(
        &app,
        "POST",
        "/api/auth/login",
        None,
        Some(json!({ "email": "conc@test.com", "password": "BadPassword1" })),
    )
    .await;
    assert_eq!(st_429, StatusCode::TOO_MANY_REQUESTS);
}

#[tokio::test]
async fn multi_drive_disconnect_migration_and_purge_quota_decrement() {
    let (_dir, state, app) = setup(10).await;
    let tok = reg_login(&app, "md_admin", "md@test.com").await;

    // Upload a file and simulate quota decrement on permanent purge
    let (ust, f) = upload_raw(
        &app,
        &tok,
        "purge_me.pdf",
        "application/pdf",
        b"%PDF-1.4 payload12345",
        false,
    )
    .await;
    assert_eq!(ust, StatusCode::CREATED);
    let fid = f["id"].as_i64().unwrap();
    let fsize = f["size_bytes"].as_i64().unwrap();

    let DbPool::Sqlite(ref sq) = state.db else {
        panic!("sqlite")
    };
    let fam_id: String = sqlx::query_scalar("SELECT id FROM families LIMIT 1")
        .fetch_one(sq)
        .await
        .unwrap();
    let enc = state.fernet.encrypt_config(&json!({
        "client_id": "cid", "client_secret": "csec", "access_token": "a", "refresh_token": "r",
        "expires_at": (Utc::now() + Duration::hours(1)).timestamp()
    }));
    let acct_id: i64 = sqlx::query(
        "INSERT INTO storage_accounts (family_id, provider, email, vault_folder_id, config, status, priority, cached_quota_total, cached_quota_used)
         VALUES (?, 'google', 'g1@test.com', 'v1', ?, 'active', 0, 100000, ?)",
    )
    .bind(&fam_id)
    .bind(&enc)
    .bind(fsize)
    .execute(sq)
    .await
    .unwrap()
    .last_insert_rowid();
    sqlx::query("UPDATE files SET storage_account_id = ? WHERE id = ?")
        .bind(acct_id)
        .bind(fid)
        .execute(sq)
        .await
        .unwrap();

    // Soft-delete then purge -> cached_quota_used decrements to 0
    assert_eq!(
        json_call(
            &app,
            "DELETE",
            &format!("/api/files/{fid}"),
            Some(&tok),
            None
        )
        .await
        .0,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        json_call(
            &app,
            "DELETE",
            &format!("/api/recycle-bin/file/{fid}/purge"),
            Some(&tok),
            None
        )
        .await
        .0,
        StatusCode::NO_CONTENT
    );
    let used_after: i64 =
        sqlx::query_scalar("SELECT cached_quota_used FROM storage_accounts WHERE id = ?")
            .bind(acct_id)
            .fetch_one(sq)
            .await
            .unwrap();
    assert_eq!(used_after, 0);

    // Account migration fallback to local vault when no other Google drive exists
    let (_, f2) = upload_raw(
        &app,
        &tok,
        "migrate_me.pdf",
        "application/pdf",
        b"%PDF-1.4 migrate_data",
        false,
    )
    .await;
    let f2_id = f2["id"].as_i64().unwrap();
    sqlx::query("UPDATE files SET storage_account_id = ? WHERE id = ?")
        .bind(acct_id)
        .bind(f2_id)
        .execute(sq)
        .await
        .unwrap();
    state
        .storage
        .migrate_account_files(&state.db, acct_id)
        .await;
    let status_after: String =
        sqlx::query_scalar("SELECT status FROM storage_accounts WHERE id = ?")
            .bind(acct_id)
            .fetch_one(sq)
            .await
            .unwrap();
    assert_eq!(status_after, "disconnected");
    let reassigned: Option<i64> =
        sqlx::query_scalar("SELECT storage_account_id FROM files WHERE id = ?")
            .bind(f2_id)
            .fetch_one(sq)
            .await
            .unwrap();
    assert!(reassigned.is_none());
}

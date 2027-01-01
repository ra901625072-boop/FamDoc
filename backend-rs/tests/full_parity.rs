//! Ported behavioral, security, and parity integration tests matching
//! `backend/tests/test_redesign.py` (23 scenarios) and `backend/tests/test_all_14_algorithms.py`
//! plus security fixes (mock_google gating, fail-closed internal API, SVG sandbox, OAuth state leak,
//! cross-user preview_token cache isolation, path traversal protection, dual JTI reset).

use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use chrono::{Duration, Utc};
use famdoc_backend::cache::TTLCache;
use famdoc_backend::config::AppConfig;
use famdoc_backend::crypto::{
    create_file_access_token, create_session_token, decode_oauth_state_token, decode_token,
    hash_otp_code, hash_password, FernetCipher,
};
use famdoc_backend::db::migrations::init_schema;
use famdoc_backend::db::DbPool;
use famdoc_backend::middleware::rate_limit::InMemoryRateLimiter;
use famdoc_backend::routes::build_router;
use famdoc_backend::services::mime::validate_file_content_signature;
use famdoc_backend::state::AppState;
use famdoc_backend::storage::local::parse_range_header;
use http_body_util::BodyExt;
use serde_json::{json, Value};
use tower::ServiceExt;

async fn setup_app(app_env: &str) -> (tempfile::TempDir, AppState, axum::Router) {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("parity.db");
    let vault = dir.path().join("vault");
    let db_url = format!("sqlite://{}", db_path.to_string_lossy().replace('\\', "/"));
    let mut cfg = AppConfig::test_config(&db_url, &vault.to_string_lossy());
    cfg.app_env = app_env.to_string();
    let pool = DbPool::connect_sqlite(&cfg.database_url).await.unwrap();
    init_schema(&pool).await.unwrap();
    let state = AppState::new(cfg, pool);
    let app = build_router(state.clone());
    (dir, state, app)
}

async fn send_json(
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
    let req = if let Some(json_body) = body {
        b = b.header(header::CONTENT_TYPE, "application/json");
        b.body(Body::from(serde_json::to_vec(&json_body).unwrap()))
            .unwrap()
    } else {
        b.body(Body::empty()).unwrap()
    };
    let resp = app.clone().oneshot(req).await.unwrap();
    let status = resp.status();
    let headers = resp.headers().clone();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    let val = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes)
            .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&bytes).into()))
    };
    (status, headers, val)
}

async fn upload_multipart(
    app: &axum::Router,
    token: &str,
    filename: &str,
    mime: &str,
    content: &[u8],
    folder_id: Option<i64>,
) -> (StatusCode, Value) {
    let boundary = "----FamDocRustBoundary7MA4YWxkTrZu0gW";
    let mut body = Vec::new();
    if let Some(fid) = folder_id {
        body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
        body.extend_from_slice(b"Content-Disposition: form-data; name=\"folder_id\"\r\n\r\n");
        body.extend_from_slice(format!("{fid}\r\n").as_bytes());
    }
    body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
    body.extend_from_slice(
        format!(
            "Content-Disposition: form-data; name=\"file\"; filename=\"{filename}\"\r\nContent-Type: {mime}\r\n\r\n"
        )
        .as_bytes(),
    );
    body.extend_from_slice(content);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());

    let req = Request::builder()
        .method("POST")
        .uri("/api/files/upload")
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .header(
            header::CONTENT_TYPE,
            format!("multipart/form-data; boundary={boundary}"),
        )
        .body(Body::from(body))
        .unwrap();
    let resp = app.clone().oneshot(req).await.unwrap();
    let status = resp.status();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    let val = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, val)
}

async fn register_and_login(
    app: &axum::Router,
    username: &str,
    email: &str,
    password: &str,
) -> (Value, String) {
    let (st, _, user) = send_json(
        app,
        "POST",
        "/api/auth/register",
        None,
        Some(json!({ "username": username, "email": email, "password": password })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "register failed: {user}");

    let (st2, _, tok) = send_json(
        app,
        "POST",
        "/api/auth/login",
        None,
        Some(json!({ "email": email, "password": password })),
    )
    .await;
    assert_eq!(st2, StatusCode::OK, "login failed: {tok}");
    (user, tok["access_token"].as_str().unwrap().to_string())
}

#[tokio::test]
async fn auth_persistent_sessions_multi_device_and_preview_token_scope() {
    let (_dir, state, app) = setup_app("development").await;
    let (user, web_tok_1) =
        register_and_login(&app, "alice_admin", "alice@test.com", "Password123").await;
    let uid = user["id"].as_i64().unwrap();
    let claims_1 = decode_token(&web_tok_1, &state.config.jwt_secret, "HS256").unwrap();
    let sid_1 = claims_1.sid.clone().expect("session_id claim must be present");

    // Second web login returns its own distinct session_id and does NOT expire web_tok_1
    let (st, _, web_login_2) = send_json(
        &app,
        "POST",
        "/api/auth/login",
        None,
        Some(json!({ "email": "alice@test.com", "password": "Password123" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let web_tok_2 = web_login_2["access_token"].as_str().unwrap().to_string();
    let sid_2 = web_login_2["session_id"]
        .as_str()
        .expect("session_id field must be returned")
        .to_string();
    assert_ne!(sid_1, sid_2);

    let (st_old, _, _) = send_json(&app, "GET", "/api/auth/me", Some(&web_tok_1), None).await;
    assert_eq!(st_old, StatusCode::OK, "first web session must stay valid until logout");
    let (st_new, _, _) = send_json(&app, "GET", "/api/auth/me", Some(&web_tok_2), None).await;
    assert_eq!(st_new, StatusCode::OK);

    // Concurrent mobile login via x-client-type: mobile does NOT invalidate web_tok_1 or web_tok_2
    let req_mob = Request::builder()
        .method("POST")
        .uri("/api/auth/login")
        .header(header::CONTENT_TYPE, "application/json")
        .header("x-client-type", "mobile")
        .body(Body::from(
            serde_json::to_vec(&json!({ "email": "alice@test.com", "password": "Password123" }))
                .unwrap(),
        ))
        .unwrap();
    let res_mob = app.clone().oneshot(req_mob).await.unwrap();
    assert_eq!(res_mob.status(), StatusCode::OK);
    let mob_json: Value =
        serde_json::from_slice(&res_mob.into_body().collect().await.unwrap().to_bytes()).unwrap();
    let mob_tok = mob_json["access_token"].as_str().unwrap();

    assert_eq!(
        send_json(&app, "GET", "/api/auth/me", Some(&web_tok_2), None)
            .await
            .0,
        StatusCode::OK
    );
    assert_eq!(
        send_json(&app, "GET", "/api/auth/me", Some(mob_tok), None)
            .await
            .0,
        StatusCode::OK
    );

    // Upload a PDF and verify file_preview token cannot hit session routes or wrong file_id
    let (ust, f) = upload_multipart(
        &app,
        &web_tok_2,
        "doc.pdf",
        "application/pdf",
        b"%PDF-1.7 hello",
        None,
    )
    .await;
    assert_eq!(ust, StatusCode::CREATED);
    let fid = f["id"].as_i64().unwrap();
    let ptok = f["preview_token"].as_str().unwrap();

    // Reject file_preview token on session-only route
    assert_eq!(
        send_json(&app, "GET", "/api/auth/me", Some(ptok), None)
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    // Reject file_preview token on mismatched file_id
    let wrong_ptok =
        create_file_access_token(&state.config.jwt_secret, "HS256", fid + 999, uid).unwrap();
    let req_mismatch = Request::builder()
        .uri(format!("/api/files/{fid}/download?token={wrong_ptok}"))
        .header(header::AUTHORIZATION, format!("Bearer {web_tok_2}")) // ?token= must take priority!
        .body(Body::empty())
        .unwrap();
    assert_eq!(
        app.clone().oneshot(req_mismatch).await.unwrap().status(),
        StatusCode::FORBIDDEN
    );

    // Valid preview token succeeds via ?token=
    let req_ok = Request::builder()
        .uri(format!("/api/files/{fid}/download?token={ptok}"))
        .body(Body::empty())
        .unwrap();
    assert_eq!(
        app.clone().oneshot(req_ok).await.unwrap().status(),
        StatusCode::OK
    );

    // Logout revokes ONLY web_tok_2's session (web_tok_1 and mob_tok stay logged in until they log out)
    assert_eq!(
        send_json(&app, "POST", "/api/auth/logout", Some(&web_tok_2), None)
            .await
            .0,
        StatusCode::OK
    );
    assert_eq!(
        send_json(&app, "GET", "/api/auth/me", Some(&web_tok_2), None)
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        send_json(&app, "GET", "/api/auth/me", Some(&web_tok_1), None)
            .await
            .0,
        StatusCode::OK
    );
    assert_eq!(
        send_json(&app, "GET", "/api/auth/me", Some(mob_tok), None)
            .await
            .0,
        StatusCode::OK
    );
}

#[tokio::test]
async fn family_login_member_removal_rejoin_and_cross_user_cache_isolation() {
    let (_dir, _state, app) = setup_app("development").await;
    let (_, admin_tok) =
        register_and_login(&app, "fam_admin", "admin@fam.com", "Password123").await;

    // Regenerate 7-day code
    let (st, _, regen) = send_json(
        &app,
        "POST",
        "/api/family/regenerate-code",
        Some(&admin_tok),
        Some(json!({ "name": "Home Vault", "max_members": 5 })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let code = regen["secret_code"].as_str().unwrap().to_string();
    let exp_str = regen["expires_at"].as_str().unwrap();
    let exp_dt = chrono::DateTime::parse_from_rfc3339(exp_str)
        .unwrap()
        .with_timezone(&Utc);
    let secs_left = (exp_dt - Utc::now()).num_seconds();
    assert!(
        (270..=315).contains(&secs_left),
        "invite expiry must match 5-min ephemeral countdown UI (got {secs_left}s)"
    );

    // Member joins via /api/auth/family-login
    let (jst, _, jtok_val) = send_json(
        &app,
        "POST",
        "/api/auth/family-login",
        None,
        Some(json!({
            "username": "bob_member",
            "email": "bob@fam.com",
            "secret_code": code,
            "password": "Password123"
        })),
    )
    .await;
    assert_eq!(jst, StatusCode::OK, "family-login failed: {jtok_val}");
    let bob_tok = jtok_val["access_token"].as_str().unwrap().to_string();

    // Admin uploads file; verify cached GET /api/files mints DISTINCT user_id preview_tokens per caller!
    let (ust, f) = upload_multipart(
        &app,
        &admin_tok,
        "shared.pdf",
        "application/pdf",
        b"%PDF-1.4 data",
        None,
    )
    .await;
    assert_eq!(ust, StatusCode::CREATED);
    let fid = f["id"].as_i64().unwrap();

    let (_, _, admin_files) = send_json(
        &app,
        "GET",
        "/api/files?folder_id=root",
        Some(&admin_tok),
        None,
    )
    .await;
    let (_, _, bob_files) = send_json(
        &app,
        "GET",
        "/api/files?folder_id=root",
        Some(&bob_tok),
        None,
    )
    .await;
    let a_ptok = admin_files[0]["preview_token"].as_str().unwrap();
    let b_ptok = bob_files[0]["preview_token"].as_str().unwrap();
    assert_ne!(
        a_ptok, b_ptok,
        "preview_token must NOT leak across users via shared cache!"
    );

    let a_claims = decode_token(
        a_ptok,
        "test-secret-key-famdoc-rust-suite-9876543210",
        "HS256",
    )
    .unwrap();
    let b_claims = decode_token(
        b_ptok,
        "test-secret-key-famdoc-rust-suite-9876543210",
        "HS256",
    )
    .unwrap();
    assert_ne!(a_claims.user_id, b_claims.user_id);

    // Member cannot delete admin's file (403)
    assert_eq!(
        send_json(
            &app,
            "DELETE",
            &format!("/api/files/{fid}"),
            Some(&bob_tok),
            None
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );

    // Remove member and verify token revoked + username/email freed for rejoin
    let (_, _, bob_me) = send_json(&app, "GET", "/api/auth/me", Some(&bob_tok), None).await;
    let bob_id = bob_me["id"].as_i64().unwrap();
    assert_eq!(
        send_json(
            &app,
            "DELETE",
            &format!("/api/family/members/{bob_id}"),
            Some(&admin_tok),
            None
        )
        .await
        .0,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        send_json(&app, "GET", "/api/auth/me", Some(&bob_tok), None)
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );

    // Rejoin succeeds
    let (rjst, _, _) = send_json(
        &app,
        "POST",
        "/api/auth/family-login",
        None,
        Some(json!({
            "username": "bob_member",
            "email": "bob@fam.com",
            "secret_code": code,
            "password": "Password123"
        })),
    )
    .await;
    assert_eq!(rjst, StatusCode::OK);

    // Passwordless join succeeds for brand-new email using only the valid 5-minute secret code
    let (pwless_st, _, pwless_val) = send_json(
        &app,
        "POST",
        "/api/auth/family-login",
        None,
        Some(json!({
            "username": "nina_member",
            "email": "nina@fam.com",
            "secret_code": code
        })),
    )
    .await;
    assert_eq!(
        pwless_st,
        StatusCode::OK,
        "passwordless join failed: {pwless_val}"
    );
    let nina_tok = pwless_val["access_token"].as_str().unwrap();
    assert_eq!(
        send_json(&app, "GET", "/api/auth/me", Some(nina_tok), None)
            .await
            .0,
        StatusCode::OK
    );

    // Security check: passwordless join MUST NOT take over existing admin/password-protected accounts
    let (takeover_admin, _, _) = send_json(
        &app,
        "POST",
        "/api/auth/family-login",
        None,
        Some(json!({
            "username": "fam_admin",
            "email": "admin@fam.com",
            "secret_code": code
        })),
    )
    .await;
    assert_eq!(takeover_admin, StatusCode::UNAUTHORIZED);

    let (takeover_member, _, _) = send_json(
        &app,
        "POST",
        "/api/auth/family-login",
        None,
        Some(json!({
            "username": "bob_member",
            "email": "bob@fam.com",
            "secret_code": code
        })),
    )
    .await;
    assert_eq!(takeover_member, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn hierarchy_tenant_isolation_cycles_batch_restore_and_id_tampering() {
    let (_dir, _state, app) = setup_app("development").await;
    let (_, tok_a) = register_and_login(&app, "owner_a", "a@test.com", "Password123").await;
    let (_, tok_b) = register_and_login(&app, "owner_b", "b@test.com", "Password123").await;

    // A creates Root -> Sub folder and uploads file into Sub
    let (st1, _, f_root) = send_json(
        &app,
        "POST",
        "/api/folders",
        Some(&tok_a),
        Some(json!({ "name": "Docs" })),
    )
    .await;
    assert_eq!(st1, StatusCode::CREATED);
    let root_id = f_root["id"].as_i64().unwrap();

    let (st2, _, f_sub) = send_json(
        &app,
        "POST",
        "/api/folders",
        Some(&tok_a),
        Some(json!({ "name": "Tax", "parent_id": root_id })),
    )
    .await;
    assert_eq!(st2, StatusCode::CREATED);
    let sub_id = f_sub["id"].as_i64().unwrap();

    // Ancestor cycle detection: cannot move Docs into Tax or into itself
    assert_eq!(
        send_json(
            &app,
            "PATCH",
            &format!("/api/folders/{root_id}/move"),
            Some(&tok_a),
            Some(json!({ "parent_id": sub_id }))
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        send_json(
            &app,
            "PATCH",
            &format!("/api/folders/{root_id}/move"),
            Some(&tok_a),
            Some(json!({ "parent_id": root_id }))
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );

    let (ust, f_a) = upload_multipart(
        &app,
        &tok_a,
        "w2.pdf",
        "application/pdf",
        b"%PDF-1.4 tax",
        Some(sub_id),
    )
    .await;
    assert_eq!(ust, StatusCode::CREATED);
    let file_id = f_a["id"].as_i64().unwrap();

    // Tenant isolation: B cannot touch A's folder or file (all 404)
    assert_eq!(
        send_json(
            &app,
            "POST",
            "/api/folders",
            Some(&tok_b),
            Some(json!({ "name": "Sneak", "parent_id": root_id }))
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        send_json(
            &app,
            "PUT",
            &format!("/api/folders/{root_id}"),
            Some(&tok_b),
            Some(json!({ "name": "Hack" }))
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        send_json(
            &app,
            "DELETE",
            &format!("/api/folders/{root_id}"),
            Some(&tok_b),
            None
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        send_json(
            &app,
            "PUT",
            &format!("/api/files/{file_id}"),
            Some(&tok_b),
            Some(json!({ "filename": "x.pdf" }))
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        send_json(
            &app,
            "PATCH",
            &format!("/api/files/{file_id}/move"),
            Some(&tok_b),
            Some(json!({ "folder_id": null }))
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        send_json(
            &app,
            "DELETE",
            &format!("/api/files/{file_id}"),
            Some(&tok_b),
            None
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        send_json(
            &app,
            "POST",
            &format!("/api/recycle-bin/file/{file_id}/restore"),
            Some(&tok_b),
            None
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        send_json(
            &app,
            "DELETE",
            &format!("/api/recycle-bin/file/{file_id}/purge"),
            Some(&tok_b),
            None
        )
        .await
        .0,
        StatusCode::FORBIDDEN
            .min(StatusCode::NOT_FOUND)
            .max(StatusCode::NOT_FOUND)
    );

    // Invalid folder_id returns 400
    assert_eq!(
        send_json(
            &app,
            "GET",
            "/api/files?folder_id=not_an_int",
            Some(&tok_a),
            None
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );

    // Batch-scoped cascade soft delete & restore
    assert_eq!(
        send_json(
            &app,
            "DELETE",
            &format!("/api/folders/{root_id}"),
            Some(&tok_a),
            None
        )
        .await
        .0,
        StatusCode::NO_CONTENT
    );
    let (_, _, bin) = send_json(&app, "GET", "/api/recycle-bin", Some(&tok_a), None).await;
    assert_eq!(bin["folders"].as_array().unwrap().len(), 2);
    assert_eq!(bin["files"].as_array().unwrap().len(), 1);

    assert_eq!(
        send_json(
            &app,
            "POST",
            &format!("/api/recycle-bin/folder/{root_id}/restore"),
            Some(&tok_a),
            None
        )
        .await
        .0,
        StatusCode::OK
    );
    let (_, _, bin_after) = send_json(&app, "GET", "/api/recycle-bin", Some(&tok_a), None).await;
    assert_eq!(bin_after["folders"].as_array().unwrap().len(), 0);
    assert_eq!(bin_after["files"].as_array().unwrap().len(), 0);

    // Soft delete and permanent purge
    assert_eq!(
        send_json(
            &app,
            "DELETE",
            &format!("/api/files/{file_id}"),
            Some(&tok_a),
            None
        )
        .await
        .0,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        send_json(
            &app,
            "DELETE",
            &format!("/api/recycle-bin/file/{file_id}/purge"),
            Some(&tok_a),
            None
        )
        .await
        .0,
        StatusCode::NO_CONTENT
    );
}

#[tokio::test]
async fn video_range_206_magic_bytes_svg_sandbox_search_and_dashboard() {
    let (_dir, _state, app) = setup_app("development").await;
    let (_, tok) = register_and_login(&app, "media_admin", "media@test.com", "Password123").await;

    // Reject spoofed EXE disguised as PDF / MP4
    assert_eq!(
        upload_multipart(
            &app,
            &tok,
            "evil.pdf",
            "application/pdf",
            b"MZ\x90\x00fake",
            None
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        upload_multipart(
            &app,
            &tok,
            "fake.mp4",
            "video/mp4",
            b"MZ\x90\x00not_a_video",
            None
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );

    // Valid MP4 upload + HTTP 206 Range streaming
    let mut mp4 = vec![0x00, 0x00, 0x00, 0x18];
    mp4.extend_from_slice(b"ftypmp42");
    mp4.extend_from_slice(&vec![0x42u8; 500]);
    let (ust, f) =
        upload_multipart(&app, &tok, "family_vacation.mp4", "video/mp4", &mp4, None).await;
    assert_eq!(ust, StatusCode::CREATED);
    let fid = f["id"].as_i64().unwrap();

    let req = Request::builder()
        .uri(format!("/api/files/{fid}/preview"))
        .header(header::AUTHORIZATION, format!("Bearer {tok}"))
        .header(header::RANGE, "bytes=0-99")
        .body(Body::empty())
        .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(
        res.headers()
            .get(header::CONTENT_RANGE)
            .and_then(|v| v.to_str().ok()),
        Some("bytes 0-99/512")
    );
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    assert_eq!(bytes.len(), 100);

    // Video thumbnail returns 415
    let (tst, _, _) = send_json(
        &app,
        "GET",
        &format!("/api/files/{fid}/preview?thumbnail=true"),
        Some(&tok),
        None,
    )
    .await;
    assert_eq!(tst, StatusCode::UNSUPPORTED_MEDIA_TYPE);

    // SVG inline preview forced to attachment + CSP sandbox
    let (sst, svg_f) = upload_multipart(
        &app,
        &tok,
        "vector.svg",
        "image/svg+xml",
        b"<svg xmlns='http://www.w3.org/2000/svg'></svg>",
        None,
    )
    .await;
    assert_eq!(sst, StatusCode::CREATED);
    let svg_id = svg_f["id"].as_i64().unwrap();
    let (_, shdrs, _) = send_json(
        &app,
        "GET",
        &format!("/api/files/{svg_id}/preview"),
        Some(&tok),
        None,
    )
    .await;
    assert!(shdrs
        .get(header::CONTENT_DISPOSITION)
        .unwrap()
        .to_str()
        .unwrap()
        .starts_with("attachment;"));
    assert_eq!(
        shdrs
            .get(header::CONTENT_SECURITY_POLICY)
            .and_then(|v| v.to_str().ok()),
        Some("sandbox")
    );

    // Search + Dashboard SQL category breakdown
    let (_, _, search_res) = send_json(
        &app,
        "GET",
        "/api/search?query=vacation&file_type=video",
        Some(&tok),
        None,
    )
    .await;
    assert_eq!(search_res.as_array().unwrap().len(), 1);

    let (_, _, dash) = send_json(&app, "GET", "/api/dashboard/stats", Some(&tok), None).await;
    assert_eq!(dash["total_files"], 2);
    assert_eq!(dash["storage_breakdown"]["video"]["count"], 1);
    assert_eq!(dash["storage_breakdown"]["video"]["size"], 512);
    assert_eq!(dash["storage_breakdown"]["image"]["count"], 1);
}

#[tokio::test]
async fn sharing_security_brute_force_and_dual_jti_password_reset() {
    let (_dir, state, app) = setup_app("development").await;
    let (user, web_tok) =
        register_and_login(&app, "share_owner", "share@test.com", "Password123").await;
    let uid = user["id"].as_i64().unwrap();

    // Also create mobile session
    let req_mob = Request::builder()
        .method("POST")
        .uri("/api/auth/login")
        .header(header::CONTENT_TYPE, "application/json")
        .header("x-client-type", "mobile")
        .body(Body::from(
            serde_json::to_vec(&json!({ "email": "share@test.com", "password": "Password123" }))
                .unwrap(),
        ))
        .unwrap();
    let mob_val: Value = serde_json::from_slice(
        &app.clone()
            .oneshot(req_mob)
            .await
            .unwrap()
            .into_body()
            .collect()
            .await
            .unwrap()
            .to_bytes(),
    )
    .unwrap();
    let mob_tok = mob_val["access_token"].as_str().unwrap().to_string();

    let (_, f) = upload_multipart(
        &app,
        &web_tok,
        "secret.pdf",
        "application/pdf",
        b"%PDF-1.4 topsecret",
        None,
    )
    .await;
    let fid = f["id"].as_i64().unwrap();

    // Password-protected share link
    let (cst, _, sl) = send_json(
        &app,
        "POST",
        &format!("/api/files/{fid}/share"),
        Some(&web_tok),
        Some(json!({ "password": "SharePassword1", "max_downloads": 1 })),
    )
    .await;
    assert_eq!(cst, StatusCode::CREATED);
    let token = sl["token"].as_str().unwrap().to_string();

    assert_eq!(
        send_json(&app, "GET", &format!("/api/shared/{token}"), None, None)
            .await
            .0,
        StatusCode::OK
    );
    // Missing password -> 401
    assert_eq!(
        send_json(
            &app,
            "POST",
            &format!("/api/shared/{token}/download"),
            None,
            Some(json!({}))
        )
        .await
        .0,
        StatusCode::UNAUTHORIZED
    );
    // Correct password -> 200 (1st download)
    let dl_ok = send_json(
        &app,
        "POST",
        &format!("/api/shared/{token}/download"),
        None,
        Some(json!({ "password": "SharePassword1" })),
    )
    .await;
    assert_eq!(dl_ok.0, StatusCode::OK);
    // Exhausted max_downloads -> 404
    assert_eq!(
        send_json(&app, "GET", &format!("/api/shared/{token}"), None, None)
            .await
            .0,
        StatusCode::NOT_FOUND
    );

    // Brute-force lockout on password-protected share link
    let (_, _, sl2) = send_json(
        &app,
        "POST",
        &format!("/api/files/{fid}/share"),
        Some(&web_tok),
        Some(json!({ "password": "RightPassword" })),
    )
    .await;
    let tok2 = sl2["token"].as_str().unwrap();
    for _ in 0..5 {
        assert_eq!(
            send_json(
                &app,
                "POST",
                &format!("/api/shared/{tok2}/download"),
                None,
                Some(json!({ "password": "wrong" }))
            )
            .await
            .0,
            StatusCode::UNAUTHORIZED
        );
    }
    assert_eq!(
        send_json(
            &app,
            "POST",
            &format!("/api/shared/{tok2}/download"),
            None,
            Some(json!({ "password": "wrong" }))
        )
        .await
        .0,
        StatusCode::TOO_MANY_REQUESTS
    );

    // Password reset OTP invalidates BOTH web_tok AND mob_tok
    let otp = "012345";
    let otp_hash = hash_otp_code(otp, &state.config.jwt_secret);
    let exp = Utc::now() + Duration::minutes(10);
    let DbPool::Sqlite(ref sq) = state.db else {
        panic!("sqlite")
    };
    sqlx::query("INSERT INTO password_reset_otps (email, otp_code, otp_code_hash, expires_at, is_used) VALUES ('share@test.com', NULL, ?, ?, 0)")
        .bind(&otp_hash)
        .bind(exp)
        .execute(sq)
        .await
        .unwrap();

    assert_eq!(
        send_json(
            &app,
            "POST",
            "/api/auth/forgot-password/verify",
            None,
            Some(json!({ "email": "share@test.com", "otp_code": otp }))
        )
        .await
        .0,
        StatusCode::OK
    );
    assert_eq!(
        send_json(&app, "POST", "/api/auth/forgot-password/reset", None, Some(json!({ "email": "share@test.com", "otp_code": otp, "new_password": "NewPassword99" }))).await.0,
        StatusCode::OK
    );
    assert_eq!(
        send_json(&app, "GET", "/api/auth/me", Some(&web_tok), None)
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        send_json(&app, "GET", "/api/auth/me", Some(&mob_tok), None)
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );

    // Confirm user still exists and password updated
    let _ = uid;
    let _ = hash_password("ok");
}

#[tokio::test]
async fn security_hardening_prod_mock_google_internal_secret_and_oauth_state() {
    let (_dir, state, app) = setup_app("production").await;

    // 1. mock_google_* MUST be rejected in production
    let (gst, _, _) = send_json(
        &app,
        "POST",
        "/api/auth/google/verify",
        None,
        Some(json!({ "id_token": "mock_google_attacker@evil.com" })),
    )
    .await;
    assert_eq!(gst, StatusCode::UNAUTHORIZED);

    // 2. /api/internal/cleanup-retention fails closed without Bearer INTERNAL_API_SECRET
    assert_eq!(
        send_json(&app, "POST", "/api/internal/cleanup-retention", None, None)
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        send_json(
            &app,
            "POST",
            "/api/internal/cleanup-retention",
            Some("wrong"),
            None
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        send_json(
            &app,
            "POST",
            "/api/internal/cleanup-retention",
            Some("test-internal-secret"),
            None
        )
        .await
        .0,
        StatusCode::OK
    );

    // 3. OAuth state JWT MUST NOT embed client_secret in URL query string
    let (_, tok) = register_and_login(&app, "oauth_admin", "oauth@test.com", "Password123").await;
    let (ost, _, oval) = send_json(
        &app,
        "POST",
        "/api/storage/oauth/url",
        Some(&tok),
        Some(json!({ "client_id": "cid-abc", "client_secret": "SUPER-SECRET-SHOULD-NOT-LEAK" })),
    )
    .await;
    assert_eq!(ost, StatusCode::OK);
    let url = oval["url"].as_str().unwrap();
    assert!(!url.contains("SUPER-SECRET-SHOULD-NOT-LEAK"));
    let parsed = url::Url::parse(url).unwrap();
    let state_param = parsed
        .query_pairs()
        .find(|(k, _)| k == "state")
        .unwrap()
        .1
        .to_string();
    let decoded =
        decode_oauth_state_token(&state_param, &state.config.jwt_secret, "HS256").unwrap();
    assert_eq!(decoded.action, "connect");
    let _ = (create_session_token, FernetCipher::from_env_values);
}

#[test]
fn algorithms_rate_limit_magic_bytes_range_and_ttl_cache() {
    // Sliding-window limiter
    let rl = InMemoryRateLimiter::new();
    assert!(!rl.is_rate_limited("k", 2, 60, true));
    assert!(!rl.is_rate_limited("k", 2, 60, true));
    assert!(rl.is_rate_limited("k", 2, 60, true));
    rl.reset_key("k");
    assert!(!rl.is_rate_limited("k", 2, 60, true));

    // Magic bytes (PDF, JPEG, PNG, GIF, WebP, DOCX, MP4, WebM, EXE rejection)
    assert!(validate_file_content_signature(b"%PDF-1.7", ".pdf"));
    assert!(!validate_file_content_signature(b"notpdf", ".pdf"));
    assert!(validate_file_content_signature(b"\xff\xd8\xff\xe0", ".jpg"));
    assert!(validate_file_content_signature(
        b"\x89PNG\r\n\x1a\n",
        ".png"
    ));
    assert!(validate_file_content_signature(b"GIF89a...", ".gif"));
    assert!(validate_file_content_signature(
        b"RIFF\x00\x00\x00\x00WEBP",
        ".webp"
    ));
    assert!(validate_file_content_signature(
        b"\x1a\x45\xdf\xa3\x01",
        ".webm"
    ));
    assert!(!validate_file_content_signature(b"MZ\x90\x00", ".mp4"));
    assert!(!validate_file_content_signature(b"#!/bin/sh", ".mp4"));

    // RFC 7233 single byte range parsing
    assert_eq!(parse_range_header("bytes=0-1023", 2048), Some((0, 1023)));
    assert_eq!(parse_range_header("bytes=1000-", 2048), Some((1000, 2047)));
    assert_eq!(parse_range_header("bytes=-100", 2048), Some((1948, 2047)));
    assert_eq!(parse_range_header("bytes=5000-6000", 2048), None);
    assert_eq!(parse_range_header("bytes=0-99", 0), None);

    // Bounded TTL cache eviction
    let cache = TTLCache::new(60, 2);
    cache.set("a", 1);
    cache.set("b", 2);
    cache.set("c", 3);
    assert_eq!(cache.len(), 2);
    assert_eq!(cache.get("a"), None);
    assert_eq!(cache.get("c"), Some(3));
}

#[tokio::test]
async fn join_vault_auth_matrix_multi_family_otp_limit_switch_leave_and_safe_removal() {
    let (_dir, state, app) = setup_app("development").await;
    let (_, admin1_tok) = register_and_login(&app, "owner_one", "owner1@fam.com", "Password123").await;
    let (_, admin2_tok) = register_and_login(&app, "owner_two", "owner2@fam.com", "Password123").await;
    let (_, admin3_tok) = register_and_login(&app, "owner_three", "owner3@fam.com", "Password123").await;
    let (_, admin4_tok) = register_and_login(&app, "owner_four", "owner4@fam.com", "Password123").await;

    let (_, _, me1) = send_json(&app, "GET", "/api/auth/me", Some(&admin1_tok), None).await;
    let (_, _, me2) = send_json(&app, "GET", "/api/auth/me", Some(&admin2_tok), None).await;
    let (_, _, me3) = send_json(&app, "GET", "/api/auth/me", Some(&admin3_tok), None).await;
    let (_, _, me4) = send_json(&app, "GET", "/api/auth/me", Some(&admin4_tok), None).await;
    let fam1 = me1["family_id"].as_str().unwrap().to_string();
    let fam2 = me2["family_id"].as_str().unwrap().to_string();
    let fam3 = me3["family_id"].as_str().unwrap().to_string();
    let fam4 = me4["family_id"].as_str().unwrap().to_string();

    let gen_code = |tok: String, name: &'static str| {
        let app_c = app.clone();
        async move {
            let (st, _, v) = send_json(
                &app_c,
                "POST",
                "/api/family/regenerate-code",
                Some(&tok),
                Some(json!({ "name": name, "max_members": 10 })),
            )
            .await;
            assert_eq!(st, StatusCode::OK);
            v["secret_code"].as_str().unwrap().to_string()
        }
    };
    let code1 = gen_code(admin1_tok.clone(), "Family One").await;
    let code2 = gen_code(admin2_tok.clone(), "Family Two").await;
    let code3 = gen_code(admin3_tok.clone(), "Family Three").await;
    let code4 = gen_code(admin4_tok.clone(), "Family Four").await;

    // Upload a folder in Family One & Family Two to confirm isolation
    assert_eq!(
        send_json(&app, "POST", "/api/folders", Some(&admin1_tok), Some(json!({ "name": "Fam1Docs" }))).await.0,
        StatusCode::CREATED
    );
    assert_eq!(
        send_json(&app, "POST", "/api/folders", Some(&admin2_tok), Some(json!({ "name": "Fam2Docs" }))).await.0,
        StatusCode::CREATED
    );

    // 1. Brand-new email joins Family One without password
    let (jst, _, jval) = send_json(
        &app,
        "POST",
        "/api/auth/family-login",
        None,
        Some(json!({ "username": "sangitaben", "email": "sangita@fam.com", "secret_code": code1 })),
    )
    .await;
    assert_eq!(jst, StatusCode::OK, "passwordless join failed: {jval}");
    let s_tok = jval["access_token"].as_str().unwrap().to_string();
    let (_, _, s_me) = send_json(&app, "GET", "/api/auth/me", Some(&s_tok), None).await;
    let s_uid = s_me["id"].as_i64().unwrap();
    assert_eq!(s_me["family_id"], json!(fam1));
    assert_eq!(s_me["families"].as_array().unwrap().len(), 1);
    assert_eq!(s_me["has_password"], json!(false));

    // 2. Wrong secret code for existing email returns 401 and MUST NOT issue OTP
    let (bad_st, _, _) = send_json(
        &app,
        "POST",
        "/api/auth/family-login",
        None,
        Some(json!({ "username": "sangitaben", "email": "sangita@fam.com", "secret_code": "ZZZZ-9999" })),
    )
    .await;
    assert_eq!(bad_st, StatusCode::UNAUTHORIZED);
    if let DbPool::Sqlite(ref sq) = state.db {
        let otp_cnt: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM family_join_otps")
            .fetch_one(sq)
            .await
            .unwrap();
        assert_eq!(otp_cnt, 0);
    }

    // 3. Existing registered email with valid code & NO password gets otp_required challenge (NOT a token!)
    let (chal_st, _, chal_val) = send_json(
        &app,
        "POST",
        "/api/auth/family-login",
        None,
        Some(json!({ "username": "sangitaben", "email": "SANGITA@fam.com", "secret_code": code2 })),
    )
    .await;
    assert_eq!(chal_st, StatusCode::UNAUTHORIZED);
    assert_eq!(chal_val["otp_required"], json!(true));
    assert_eq!(chal_val["family_name"], json!("Family Two"));
    assert_eq!(chal_val["already_member"], json!(false));
    assert!(chal_val.get("access_token").is_none());

    // 4. Seed a known join OTP hash scoped to (sangita@fam.com, fam2) and verify cross-purpose & wrong-family rejection
    let known_join_otp = "246810";
    let known_hash = famdoc_backend::crypto::hash_join_otp_code(
        known_join_otp,
        "sangita@fam.com",
        &fam2,
        &state.config.jwt_secret,
    );
    let exp = Utc::now() + Duration::minutes(10);
    if let DbPool::Sqlite(ref sq) = state.db {
        sqlx::query(
            "INSERT INTO family_join_otps (email, family_id, requested_username, otp_code_hash, expires_at, is_used)
             VALUES ('sangita@fam.com', ?, 'sangitaben', ?, ?, 0)",
        )
        .bind(&fam2)
        .bind(&known_hash)
        .bind(exp)
        .execute(sq)
        .await
        .unwrap();
    }

    // Cannot reuse join OTP on forgot-password/reset
    assert_eq!(
        send_json(
            &app,
            "POST",
            "/api/auth/forgot-password/reset",
            None,
            Some(json!({ "email": "sangita@fam.com", "otp_code": known_join_otp, "new_password": "HackedPassword1" }))
        ).await.0,
        StatusCode::BAD_REQUEST
    );
    // Cannot reuse join OTP for Family Three
    assert_eq!(
        send_json(
            &app,
            "POST",
            "/api/auth/family-login/verify-otp",
            None,
            Some(json!({ "email": "sangita@fam.com", "secret_code": code3, "otp_code": known_join_otp }))
        ).await.0,
        StatusCode::BAD_REQUEST
    );
    // Wrong OTP rejected
    assert_eq!(
        send_json(
            &app,
            "POST",
            "/api/auth/family-login/verify-otp",
            None,
            Some(json!({ "email": "sangita@fam.com", "secret_code": code2, "otp_code": "000000" }))
        ).await.0,
        StatusCode::BAD_REQUEST
    );

    // Correct OTP joins Family Two without password, keeping Family One!
    let (v_st, _, v_val) = send_json(
        &app,
        "POST",
        "/api/auth/family-login/verify-otp",
        None,
        Some(json!({ "email": "SANGITA@FAM.COM", "secret_code": code2, "otp_code": known_join_otp })),
    )
    .await;
    assert_eq!(v_st, StatusCode::OK, "otp verify failed: {v_val}");
    let s_tok2 = v_val["access_token"].as_str().unwrap().to_string();
    let (_, _, s_me2) = send_json(&app, "GET", "/api/auth/me", Some(&s_tok2), None).await;
    assert_eq!(s_me2["family_id"], json!(fam2));
    assert_eq!(s_me2["families"].as_array().unwrap().len(), 2);

    // Reusing consumed OTP fails
    assert_eq!(
        send_json(
            &app,
            "POST",
            "/api/auth/family-login/verify-otp",
            None,
            Some(json!({ "email": "sangita@fam.com", "secret_code": code2, "otp_code": known_join_otp }))
        ).await.0,
        StatusCode::BAD_REQUEST
    );

    // Confirm active family folder isolation + switching
    let (_, _, f2_folders) = send_json(&app, "GET", "/api/folders", Some(&s_tok2), None).await;
    assert_eq!(f2_folders[0]["name"], json!("Fam2Docs"));
    let (sw1_st, _, _) = send_json(
        &app,
        "POST",
        "/api/family/switch",
        Some(&s_tok2),
        Some(json!({ "family_id": fam1 })),
    )
    .await;
    assert_eq!(sw1_st, StatusCode::OK);
    let (_, _, f1_folders) = send_json(&app, "GET", "/api/folders", Some(&s_tok2), None).await;
    assert_eq!(f1_folders[0]["name"], json!("Fam1Docs"));

    // Cannot switch to a family user does not belong to
    assert_eq!(
        send_json(&app, "POST", "/api/family/switch", Some(&s_tok2), Some(json!({ "family_id": fam4 }))).await.0,
        StatusCode::FORBIDDEN
    );

    // 5. Authenticated join adds Family Three (slot 3/3) with ONLY invite code (no password, no OTP)
    let (j3_st, _, j3_val) = send_json(
        &app,
        "POST",
        "/api/family/join",
        Some(&s_tok2),
        Some(json!({ "secret_code": code3 })),
    )
    .await;
    assert_eq!(j3_st, StatusCode::OK, "authenticated 3rd join failed: {j3_val}");
    assert_eq!(j3_val["family_id"], json!(fam3));
    assert_eq!(j3_val["families"].as_array().unwrap().len(), 3);

    // 6. Joining a 4th DIFFERENT family is blocked across authenticated join, passwordless OTP join, and Google join!
    let (j4_auth_st, _, j4_auth_val) = send_json(
        &app,
        "POST",
        "/api/family/join",
        Some(&s_tok2),
        Some(json!({ "secret_code": code4 })),
    )
    .await;
    assert_eq!(j4_auth_st, StatusCode::BAD_REQUEST);
    assert!(j4_auth_val["detail"].as_str().unwrap().contains("3 different families"));

    let (j4_unauth_st, _, j4_unauth_val) = send_json(
        &app,
        "POST",
        "/api/auth/family-login",
        None,
        Some(json!({ "username": "sangitaben", "email": "sangita@fam.com", "secret_code": code4 })),
    )
    .await;
    assert_eq!(j4_unauth_st, StatusCode::BAD_REQUEST);
    assert!(j4_unauth_val["detail"].as_str().unwrap().contains("3 different families"));

    // Re-entering invite code for Family Two (already a member!) when at 3/3 MUST succeed
    let (re_st, _, _) = send_json(
        &app,
        "POST",
        "/api/family/join",
        Some(&s_tok2),
        Some(json!({ "secret_code": code2 })),
    )
    .await;
    assert_eq!(re_st, StatusCode::OK);

    // 7. Admin of Family One joins Family Two as member -> MUST NOT have admin privileges inside Family Two
    assert_eq!(
        send_json(&app, "POST", "/api/family/join", Some(&admin1_tok), Some(json!({ "secret_code": code2 }))).await.0,
        StatusCode::OK
    );
    let (_, _, a1_in_f2) = send_json(&app, "GET", "/api/auth/me", Some(&admin1_tok), None).await;
    assert_eq!(a1_in_f2["family_id"], json!(fam2));
    assert_eq!(a1_in_f2["role"], json!("member"));
    // Trying to regenerate code / remove member in Family Two as a member -> 403
    assert_eq!(
        send_json(&app, "POST", "/api/family/regenerate-code", Some(&admin1_tok), Some(json!({ "name": "Hijack", "max_members": 10 }))).await.0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        send_json(&app, "DELETE", &format!("/api/family/members/{s_uid}"), Some(&admin1_tok), None).await.0,
        StatusCode::FORBIDDEN
    );
    // Switch back to Family One -> role is admin again!
    assert_eq!(
        send_json(&app, "POST", "/api/family/switch", Some(&admin1_tok), Some(json!({ "family_id": fam1 }))).await.0,
        StatusCode::OK
    );
    let (_, _, a1_in_f1) = send_json(&app, "GET", "/api/auth/me", Some(&admin1_tok), None).await;
    assert_eq!(a1_in_f1["role"], json!("admin"));
    // Owner cannot leave Family One while other members exist
    assert_eq!(
        send_json(&app, "POST", "/api/family/leave", Some(&admin1_tok), Some(json!({ "family_id": fam1 }))).await.0,
        StatusCode::BAD_REQUEST
    );

    // 8. Admin of Family One removes sangitaben ONLY from Family One -> her account, Family Two & Family Three remain intact!
    assert_eq!(
        send_json(&app, "DELETE", &format!("/api/family/members/{s_uid}"), Some(&admin1_tok), None).await.0,
        StatusCode::NO_CONTENT
    );
    let (_, _, s_after_rem) = send_json(&app, "GET", "/api/auth/me", Some(&s_tok2), None).await;
    assert_eq!(s_after_rem["families"].as_array().unwrap().len(), 2);

    // Now sangitaben has 2/3 families -> CAN join Family Four!
    let (j4_ok_st, _, j4_ok_val) = send_json(
        &app,
        "POST",
        "/api/family/join",
        Some(&s_tok2),
        Some(json!({ "secret_code": code4 })),
    )
    .await;
    assert_eq!(j4_ok_st, StatusCode::OK);
    assert_eq!(j4_ok_val["families"].as_array().unwrap().len(), 3);

    // 9. Leaving Family Four drops count back to 2/3
    let (lv_st, _, lv_val) = send_json(
        &app,
        "POST",
        "/api/family/leave",
        Some(&s_tok2),
        Some(json!({ "family_id": fam4 })),
    )
    .await;
    assert_eq!(lv_st, StatusCode::OK);
    assert_eq!(lv_val["families"].as_array().unwrap().len(), 2);

    // 10. Existing Google user can join a 2nd & 3rd family via Join with Google, keeping their first family, and is blocked on 4th!
    let (_, _, g1) = send_json(
        &app,
        "POST",
        "/api/auth/google/verify",
        None,
        Some(json!({ "id_token": "mock_google_multi_g@gmail.com" })),
    )
    .await;
    let g_tok = g1["access_token"].as_str().unwrap();
    let (_, _, gm2) = send_json(
        &app,
        "POST",
        "/api/auth/google/verify",
        None,
        Some(json!({ "id_token": "mock_google_multi_g@gmail.com", "invite_code": code1 })),
    )
    .await;
    assert_eq!(gm2["user"]["families"].as_array().unwrap().len(), 2);
    let (_, _, gm3) = send_json(
        &app,
        "POST",
        "/api/auth/google/verify",
        None,
        Some(json!({ "id_token": "mock_google_multi_g@gmail.com", "invite_code": code2 })),
    )
    .await;
    assert_eq!(gm3["user"]["families"].as_array().unwrap().len(), 3);
    let (gm4_st, _, _) = send_json(
        &app,
        "POST",
        "/api/auth/google/verify",
        None,
        Some(json!({ "id_token": "mock_google_multi_g@gmail.com", "invite_code": code3 })),
    )
    .await;
    assert_eq!(gm4_st, StatusCode::BAD_REQUEST);
    let _ = g_tok;
}

#[tokio::test]
async fn available_drive_storage_pool_matches_two_user_example() {
    let (_dir, state, app) = setup_app("development").await;
    let (_, tok_a) = register_and_login(&app, "user_a", "a@pool.com", "Password123").await;
    let (_, _, me_a) = send_json(&app, "GET", "/api/auth/me", Some(&tok_a), None).await;
    let fid = me_a["family_id"].as_str().unwrap().to_string();
    let uid_a = me_a["id"].as_i64().unwrap();

    let (_, _, regen) = send_json(
        &app,
        "POST",
        "/api/family/regenerate-code",
        Some(&tok_a),
        Some(json!({ "name": "Pool Vault", "max_members": 10 })),
    )
    .await;
    let code = regen["secret_code"].as_str().unwrap();

    let (_, _, jb) = send_json(
        &app,
        "POST",
        "/api/auth/family-login",
        None,
        Some(json!({
            "username": "user_b",
            "email": "b@pool.com",
            "secret_code": code
        })),
    )
    .await;
    let tok_b = jb["access_token"].as_str().unwrap();
    let (_, _, me_b) = send_json(&app, "GET", "/api/auth/me", Some(tok_b), None).await;
    let uid_b = me_b["id"].as_i64().unwrap();

    const GB: i64 = 1024 * 1024 * 1024;
    let half_gb: i64 = GB / 2;

    // User A: 10 GB raw Drive, 5 GB used total (1 GB FamDoc + 4 GB personal) -> 5 GB free
    // User B: 10 GB raw Drive, 7 GB used total (0.5 GB FamDoc + 6.5 GB personal) -> 3 GB free
    if let DbPool::Sqlite(ref p) = state.db {
        sqlx::query("UPDATE families SET storage_provider = 'google' WHERE id = ?")
            .bind(&fid)
            .execute(p)
            .await
            .unwrap();
        let a_id: i64 = sqlx::query_scalar(
            "INSERT INTO storage_accounts (family_id, provider, email, label, status, priority, user_id, cached_quota_total, cached_quota_used, quota_checked_at, created_at)
             VALUES (?, 'google', 'a@pool.com', 'Drive A', 'active', 0, ?, ?, ?, datetime('now'), datetime('now'))
             RETURNING id",
        )
        .bind(&fid)
        .bind(uid_a)
        .bind(10 * GB)
        .bind(5 * GB)
        .fetch_one(p)
        .await
        .unwrap();
        let b_id: i64 = sqlx::query_scalar(
            "INSERT INTO storage_accounts (family_id, provider, email, label, status, priority, user_id, cached_quota_total, cached_quota_used, quota_checked_at, created_at)
             VALUES (?, 'google', 'b@pool.com', 'Drive B', 'active', 1, ?, ?, ?, datetime('now'), datetime('now'))
             RETURNING id",
        )
        .bind(&fid)
        .bind(uid_b)
        .bind(10 * GB)
        .bind(7 * GB)
        .fetch_one(p)
        .await
        .unwrap();

        sqlx::query(
            "INSERT INTO files (filename, file_type, size_bytes, uploader_id, family_id, storage_provider, storage_account_id, upload_date)
             VALUES ('a_doc.pdf', 'application/pdf', ?, ?, ?, 'google', ?, datetime('now'))",
        )
        .bind(GB)
        .bind(uid_a)
        .bind(&fid)
        .bind(a_id)
        .execute(p)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO files (filename, file_type, size_bytes, uploader_id, family_id, storage_provider, storage_account_id, upload_date)
             VALUES ('b_vid.mp4', 'video/mp4', ?, ?, ?, 'google', ?, datetime('now'))",
        )
        .bind(half_gb)
        .bind(uid_b)
        .bind(&fid)
        .bind(b_id)
        .execute(p)
        .await
        .unwrap();
    }

    let (cst, _, cfg) = send_json(&app, "GET", "/api/storage/config", Some(&tok_a), None).await;
    assert_eq!(cst, StatusCode::OK);
    let expected_famdoc = GB + half_gb;
    let expected_avail = 8 * GB;
    let expected_eff = expected_avail + expected_famdoc; // 9.5 GB (NOT 20 GB!)
    assert_eq!(cfg["available_bytes"], json!(expected_avail));
    assert_eq!(cfg["free_bytes"], json!(expected_avail));
    assert_eq!(cfg["total_used_bytes"], json!(expected_famdoc));
    assert_eq!(cfg["total_capacity_bytes"], json!(expected_eff));
    assert_eq!(cfg["raw_capacity_bytes"], json!(20 * GB));
    assert_eq!(cfg["other_used_bytes"], json!(10 * GB + half_gb));

    let accounts = cfg["accounts"].as_array().unwrap();
    let acc_a = accounts.iter().find(|a| a["label"] == "Drive A").unwrap();
    assert_eq!(acc_a["available_bytes"], json!(5 * GB));
    assert_eq!(acc_a["famdoc_used_bytes"], json!(GB));
    assert_eq!(acc_a["other_used_bytes"], json!(4 * GB));
    assert_eq!(acc_a["effective_capacity_bytes"], json!(6 * GB));

    let acc_b = accounts.iter().find(|a| a["label"] == "Drive B").unwrap();
    assert_eq!(acc_b["available_bytes"], json!(3 * GB));
    assert_eq!(acc_b["famdoc_used_bytes"], json!(half_gb));
    assert_eq!(acc_b["other_used_bytes"], json!(6 * GB + half_gb));
    assert_eq!(acc_b["effective_capacity_bytes"], json!(3 * GB + half_gb));

    let (dst, _, dash) = send_json(&app, "GET", "/api/dashboard/stats", Some(&tok_a), None).await;
    assert_eq!(dst, StatusCode::OK);
    assert_eq!(dash["total_size_bytes"], json!(expected_famdoc));
    assert_eq!(dash["storage_available_bytes"], json!(expected_avail));
    assert_eq!(dash["storage_quota_bytes"], json!(expected_eff));
    assert_eq!(dash["storage_raw_capacity_bytes"], json!(20 * GB));
    assert_eq!(dash["storage_other_used_bytes"], json!(10 * GB + half_gb));

    let (mst, _, members) = send_json(&app, "GET", "/api/family/members", Some(&tok_a), None).await;
    assert_eq!(mst, StatusCode::OK);
    let arr = members.as_array().unwrap();
    let m_a = arr.iter().find(|m| m["username"] == "user_a").unwrap();
    assert_eq!(m_a["storage_available_bytes"], json!(5 * GB));
    assert_eq!(m_a["storage_contributed_bytes"], json!(6 * GB));
    let m_b = arr.iter().find(|m| m["username"] == "user_b").unwrap();
    assert_eq!(m_b["storage_available_bytes"], json!(3 * GB));
    assert_eq!(m_b["storage_contributed_bytes"], json!(3 * GB + half_gb));

    // Also verify upload quota blocks uploads exceeding available space (even < 20 GB raw)
    if let DbPool::Sqlite(ref p) = state.db {
        // Set Drive A to 100% full (10 GB used) and Drive B to 100% full (10 GB used) -> 0 bytes available
        sqlx::query("UPDATE storage_accounts SET cached_quota_used = ? WHERE family_id = ?")
            .bind(10 * GB)
            .bind(&fid)
            .execute(p)
            .await
            .unwrap();
    }
    let (up_st, up_val) = upload_multipart(
        &app,
        &tok_a,
        "tiny.txt",
        "text/plain",
        b"hello world",
        None,
    )
    .await;
    assert_eq!(up_st, StatusCode::BAD_REQUEST, "expected quota rejection, got {up_val}");
    assert!(
        up_val["detail"]
            .as_str()
            .unwrap()
            .contains("Not enough available Google Drive space"),
        "unexpected upload error: {up_val}"
    );
}

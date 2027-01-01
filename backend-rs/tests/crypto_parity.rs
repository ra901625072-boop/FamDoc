use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use famdoc_backend::config::{normalize_database_url, AppConfig, DEFAULT_JWT_SECRET};
use famdoc_backend::crypto::{
    create_file_access_token, create_session_token, decode_token, hash_family_secret_code_lookup,
    hash_otp_code, hash_password, verify_otp_code, verify_password, FernetCipher,
};
use famdoc_backend::db::migrations::init_schema;
use famdoc_backend::db::DbPool;
use famdoc_backend::routes::build_router;
use famdoc_backend::state::AppState;
use http_body_util::BodyExt;
use serde_json::Value;
use tower::ServiceExt;

fn load_fixture() -> Value {
    let raw = include_str!("fixtures/crypto_parity.json");
    serde_json::from_str(raw).expect("valid crypto parity fixture JSON")
}

#[test]
fn fernet_decrypts_python_tokens_for_all_key_modes() {
    let fx = load_fixture();
    let expected = &fx["sample_cfg"];
    let jwt_secret = fx["jwt_secret"].as_str().unwrap();

    // 1. Valid 32-byte urlsafe base64 key
    let c_b64 = FernetCipher::from_env_values(fx["enc_key_b64"].as_str(), jwt_secret);
    assert_eq!(
        c_b64.decrypt_config(fx["fernet_b64"].as_str().unwrap()),
        *expected
    );

    // 2. Arbitrary passphrase SHA-256 derived key
    let c_raw = FernetCipher::from_env_values(fx["enc_key_raw"].as_str(), jwt_secret);
    assert_eq!(
        c_raw.decrypt_config(fx["fernet_raw"].as_str().unwrap()),
        *expected
    );

    // 3. JWT_SECRET SHA-256 fallback key
    let c_jwt = FernetCipher::from_env_values(None, jwt_secret);
    assert_eq!(
        c_jwt.decrypt_config(fx["fernet_jwt"].as_str().unwrap()),
        *expected
    );

    // 4. Rust encrypt -> Rust decrypt round-trip
    let tok = c_b64.encrypt_config(expected);
    assert_eq!(c_b64.decrypt_config(&tok), *expected);

    // 5. Legacy plaintext JSON fallback
    let plain_json = serde_json::to_string(expected).unwrap();
    assert_eq!(c_b64.decrypt_config(&plain_json), *expected);

    // 6. Wrong key fails signature and returns empty object when non-JSON
    let c_other = FernetCipher::from_env_values(Some("wrong-key-value"), "other-jwt");
    assert_eq!(
        c_other.decrypt_config(fx["fernet_b64"].as_str().unwrap()),
        serde_json::json!({})
    );
}

#[test]
fn bcrypt_family_code_and_otp_match_python() {
    let fx = load_fixture();
    let pw = fx["password"].as_str().unwrap();
    let pw_hash = fx["password_hash"].as_str().unwrap();
    assert!(verify_password(pw, pw_hash));
    assert!(!verify_password("WrongPassword", pw_hash));

    let rust_hash = hash_password("NewPass123").unwrap();
    assert!(verify_password("NewPass123", &rust_hash));

    // Family secret code uppercase hyphen-stripped SHA-256 + bcrypt fallback
    let formatted = fx["family_code_formatted"].as_str().unwrap();
    assert_eq!(
        hash_family_secret_code_lookup(&formatted.to_lowercase()),
        fx["family_code_sha256"].as_str().unwrap()
    );
    assert!(verify_password(
        &formatted.replace('-', ""),
        fx["family_code_bcrypt"].as_str().unwrap()
    ));

    // OTP SHA-256 constant-time verify (including leading zero preservation)
    let jwt_secret = fx["jwt_secret"].as_str().unwrap();
    let otp = fx["otp"].as_str().unwrap();
    let otp_hash = fx["otp_hash"].as_str().unwrap();
    assert_eq!(hash_otp_code(otp, jwt_secret), otp_hash);
    assert!(verify_otp_code(otp, Some(otp_hash), None, jwt_secret));
    assert!(!verify_otp_code("042008", Some(otp_hash), None, jwt_secret));
}

#[test]
fn jwt_decodes_python_session_and_preview_tokens() {
    let fx = load_fixture();
    let secret = fx["jwt_secret"].as_str().unwrap();

    let s_claims = decode_token(fx["session_jwt"].as_str().unwrap(), secret, "HS256").unwrap();
    assert_eq!(s_claims.sub.as_deref(), Some("alice@example.com"));
    assert_eq!(s_claims.id, Some(7));
    assert_eq!(s_claims.role.as_deref(), Some("admin"));
    assert_eq!(s_claims.client_type.as_deref(), Some("web"));
    assert_eq!(s_claims.scope.as_deref(), Some("session"));
    assert_eq!(
        s_claims.jti.as_deref(),
        Some("11111111-2222-3333-4444-555555555555")
    );

    let p_claims = decode_token(fx["preview_jwt"].as_str().unwrap(), secret, "HS256").unwrap();
    assert_eq!(p_claims.file_id, Some(42));
    assert_eq!(p_claims.user_id, Some(7));
    assert_eq!(p_claims.scope.as_deref(), Some("file_preview"));

    // Rust-issued tokens round-trip with identical claims
    let (tok, jti) = create_session_token(
        secret,
        "HS256",
        "bob@example.com",
        9,
        "member",
        "mobile",
        None,
    )
    .unwrap();
    let decoded = decode_token(&tok, secret, "HS256").unwrap();
    assert_eq!(decoded.jti.as_deref(), Some(jti.as_str()));
    assert_eq!(decoded.client_type.as_deref(), Some("mobile"));

    let ptok = create_file_access_token(secret, "HS256", 99, 9).unwrap();
    let pdec = decode_token(&ptok, secret, "HS256").unwrap();
    assert_eq!(pdec.file_id, Some(99));
    assert_eq!(pdec.user_id, Some(9));
    assert_eq!(pdec.scope.as_deref(), Some("file_preview"));
}

#[test]
fn config_normalizes_urls_and_aborts_default_secret_in_prod() {
    assert_eq!(
        normalize_database_url("postgres://u:p@ep-pooler.neon.tech/neondb"),
        "postgresql://u:p@ep-pooler.neon.tech/neondb?sslmode=require"
    );
    assert_eq!(
        normalize_database_url("postgresql+psycopg2://u:p@localhost/db"),
        "postgresql://u:p@localhost/db"
    );
    assert_eq!(
        normalize_database_url("sqlite:///./family_documents.db"),
        "sqlite://./family_documents.db"
    );

    let mut cfg = AppConfig::test_config("sqlite::memory:", "vault");
    cfg.app_env = "production".to_string();
    cfg.jwt_secret = DEFAULT_JWT_SECRET.to_string();
    cfg.is_default_jwt_secret = true;
    assert!(cfg.validate_startup().is_err());

    cfg.app_env = "development".to_string();
    assert!(cfg.validate_startup().is_ok());
}

#[tokio::test]
async fn health_cors_and_idempotent_sqlite_schema() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("test.db");
    let db_url = format!("sqlite://{}", db_path.to_string_lossy().replace('\\', "/"));
    let cfg = AppConfig::test_config(&db_url, &dir.path().to_string_lossy());
    let pool = DbPool::connect_sqlite(&cfg.database_url).await.unwrap();

    // Idempotent double run
    init_schema(&pool).await.unwrap();
    init_schema(&pool).await.unwrap();

    // Verify all 12 tables exist
    let DbPool::Sqlite(ref sq) = pool else {
        panic!("expected sqlite")
    };
    let tables: Vec<(String,)> =
        sqlx::query_as("SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%' ORDER BY name")
            .fetch_all(sq)
            .await
            .unwrap();
    let names: Vec<&str> = tables.iter().map(|t| t.0.as_str()).collect();
    assert_eq!(
        names,
        vec![
            "audit_logs",
            "families",
            "family_join_otps",
            "family_members",
            "files",
            "folders",
            "password_reset_otps",
            "revoked_tokens",
            "shared_links",
            "storage_accounts",
            "user_sessions",
            "users",
        ]
    );

    let app = build_router(AppState::new(cfg, pool));
    let req = Request::builder()
        .uri("/api/health")
        .header(header::ORIGIN, "https://my-app.vercel.app")
        .body(Body::empty())
        .unwrap();
    let res = app.oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(
        res.headers()
            .get(header::ACCESS_CONTROL_ALLOW_ORIGIN)
            .and_then(|v| v.to_str().ok()),
        Some("https://my-app.vercel.app")
    );
    let body = res.into_body().collect().await.unwrap().to_bytes();
    let json: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(json["status"], "ok");
    assert_eq!(json["db_mode"], "single_primary");
}

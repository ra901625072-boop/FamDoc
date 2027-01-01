use crate::crypto::{
    create_persistent_session_token, hash_family_secret_code_lookup, hash_join_otp_code,
    hash_otp_code, hash_password, verify_join_otp_code, verify_otp_code, verify_password,
};
use crate::db::models::{FamilyRow, UserResponse, UserRow, MAX_FAMILIES_PER_USER};
use crate::db::repo::{
    build_user_response, count_user_families, create_user_session, get_user_membership_role,
    insert_family_member_with_limits, map_family_pg, map_family_sq, map_user_pg, map_user_sq,
    pg_dt, pg_i64, resolve_active_family_and_role, revoke_all_user_sessions, revoke_user_session,
    sq_dt, InsertMemberOutcome,
};
use crate::db::DbPool;
use crate::error::{AppError, AppResult};
use crate::middleware::auth::{detect_client_type, extract_bearer_token, require_session};
use crate::middleware::client_ip::ClientIp;
use crate::routes::family::generate_family_secret_code;
use crate::services::email::{send_join_family_otp_email, send_otp_email};
use crate::state::AppState;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use chrono::{Duration, Utc};
use rand::Rng;
use regex::Regex;
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::Row;
use std::sync::OnceLock;

#[derive(Debug, Deserialize)]
pub struct UserRegister {
    pub username: String,
    pub email: String,
    pub password: String,
}

#[derive(Debug, Deserialize)]
pub struct UserLogin {
    pub email: String,
    pub password: String,
}

#[derive(Debug, Deserialize)]
pub struct GoogleAuthVerify {
    pub id_token: String,
    pub invite_code: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct FamilyLogin {
    pub username: String,
    pub email: String,
    pub secret_code: String,
    pub password: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct FamilyJoinOtpVerify {
    pub email: String,
    pub secret_code: String,
    pub otp_code: String,
}

#[derive(Debug, Deserialize)]
pub struct FamilyJoinOtpResend {
    pub email: String,
    pub secret_code: String,
}

#[derive(Debug, Deserialize)]
pub struct UserProfileUpdate {
    pub username: Option<String>,
    pub password: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct PasswordResetRequest {
    pub email: String,
}

#[derive(Debug, Deserialize)]
pub struct PasswordResetVerify {
    pub email: String,
    pub otp_code: String,
}

#[derive(Debug, Deserialize)]
pub struct PasswordResetConfirm {
    pub email: String,
    pub otp_code: String,
    pub new_password: String,
}

fn validate_email(email: &str) -> Result<String, AppError> {
    let trimmed = email.trim();
    if trimmed.is_empty() || !trimmed.contains('@') || !trimmed.contains('.') || trimmed.len() > 255
    {
        return Err(AppError::UnprocessableEntity(
            "value is not a valid email address".to_string(),
        ));
    }
    Ok(trimmed.to_string())
}

fn validate_username(username: &str, allow_spaces: bool) -> Result<(), AppError> {
    static RE_STRICT: OnceLock<Regex> = OnceLock::new();
    static RE_SPACES: OnceLock<Regex> = OnceLock::new();
    let len = username.chars().count();
    if !(3..=20).contains(&len) {
        return Err(AppError::UnprocessableEntity(
            "Username must be between 3 and 20 characters".to_string(),
        ));
    }
    let re = if allow_spaces {
        RE_SPACES.get_or_init(|| Regex::new(r"^[a-zA-Z0-9_\s]+$").unwrap())
    } else {
        RE_STRICT.get_or_init(|| Regex::new(r"^[a-zA-Z0-9_]+$").unwrap())
    };
    if !re.is_match(username) {
        return Err(AppError::UnprocessableEntity(
            "String should match pattern '^[a-zA-Z0-9_]+$'".to_string(),
        ));
    }
    Ok(())
}

fn validate_password_strength(pw: &str) -> Result<(), AppError> {
    if pw.chars().count() < 8 {
        return Err(AppError::UnprocessableEntity(
            "Password must be at least 8 characters long".to_string(),
        ));
    }
    if !pw.chars().any(|c| c.is_ascii_uppercase()) {
        return Err(AppError::UnprocessableEntity(
            "Password must contain at least one uppercase letter".to_string(),
        ));
    }
    if !pw.chars().any(|c| c.is_ascii_digit()) {
        return Err(AppError::UnprocessableEntity(
            "Password must contain at least one number".to_string(),
        ));
    }
    Ok(())
}

fn random_family_id() -> String {
    const CHARS: &[u8] = b"abcdefghijklmnopqrstuvwxyz0123456789";
    let mut rng = rand::thread_rng();
    (0..12)
        .map(|_| CHARS[rng.gen_range(0..CHARS.len())] as char)
        .collect()
}

pub fn random_otp_6() -> String {
    let mut rng = rand::thread_rng();
    let n: u32 = rng.gen_range(0..1_000_000);
    format!("{n:06}")
}

async fn check_login_rate_limit(state: &AppState, ip: &str) -> AppResult<()> {
    if state
        .rate_limiter
        .is_rate_limited(&format!("auth_login:{ip}"), 25, 60, true)
        .await
    {
        return Err(AppError::too_many(
            "Too many login attempts. Please wait 1 minute before trying again.",
        ));
    }
    Ok(())
}

async fn issue_and_persist_session(
    state: &AppState,
    user: &UserRow,
    client_type: &str,
    headers: &HeaderMap,
) -> AppResult<Value> {
    let (token, jti, session_id) = create_persistent_session_token(
        &state.config.jwt_secret,
        &state.config.jwt_algorithm,
        &user.email,
        user.id,
        &user.role,
        client_type,
    )
    .map_err(AppError::internal)?;

    let user_agent = headers.get("user-agent").and_then(|v| v.to_str().ok());
    create_user_session(
        &state.db,
        &session_id,
        user.id,
        client_type,
        &jti,
        user_agent,
        user.family_id.as_deref(),
    )
    .await?;

    let user_resp = build_user_response(&state.db, user).await?;

    Ok(json!({
        "access_token": token,
        "token_type": "bearer",
        "session_id": session_id,
        "user": user_resp
    }))
}

pub async fn set_user_jti(
    pool: &DbPool,
    user_id: i64,
    client_type: &str,
    jti: Option<&str>,
) -> Result<(), sqlx::Error> {
    let col = if client_type == "mobile" {
        "mobile_token_jti"
    } else {
        "current_token_jti"
    };
    match pool {
        DbPool::Sqlite(p) => {
            let sql = format!("UPDATE users SET {col} = ? WHERE id = ?");
            sqlx::query(&sql).bind(jti).bind(user_id).execute(p).await?;
        }
        DbPool::Postgres(p) => {
            let sql = format!("UPDATE users SET {col} = $1 WHERE id = $2");
            sqlx::query(&sql)
                .bind(jti)
                .bind(user_id as i32)
                .execute(p)
                .await?;
        }
    }
    Ok(())
}

async fn find_user_by_email(
    pool: &DbPool,
    email: &str,
    case_insensitive: bool,
) -> Result<Option<UserRow>, sqlx::Error> {
    match pool {
        DbPool::Sqlite(p) => {
            let sql = if case_insensitive {
                "SELECT u.*, (SELECT fm.family_id FROM family_members fm WHERE fm.user_id = u.id ORDER BY fm.id ASC LIMIT 1) AS family_id
                 FROM users u WHERE LOWER(u.email) = LOWER(?)"
            } else {
                "SELECT u.*, (SELECT fm.family_id FROM family_members fm WHERE fm.user_id = u.id ORDER BY fm.id ASC LIMIT 1) AS family_id
                 FROM users u WHERE u.email = ?"
            };
            let row = sqlx::query(sql).bind(email).fetch_optional(p).await?;
            Ok(row.as_ref().map(map_user_sq))
        }
        DbPool::Postgres(p) => {
            let sql = if case_insensitive {
                "SELECT u.*, (SELECT fm.family_id FROM family_members fm WHERE fm.user_id = u.id ORDER BY fm.id ASC LIMIT 1) AS family_id
                 FROM users u WHERE LOWER(u.email) = LOWER($1)"
            } else {
                "SELECT u.*, (SELECT fm.family_id FROM family_members fm WHERE fm.user_id = u.id ORDER BY fm.id ASC LIMIT 1) AS family_id
                 FROM users u WHERE u.email = $1"
            };
            let row = sqlx::query(sql).bind(email).fetch_optional(p).await?;
            Ok(row.as_ref().map(map_user_pg))
        }
    }
}

async fn find_user_by_username(
    pool: &DbPool,
    username: &str,
) -> Result<Option<UserRow>, sqlx::Error> {
    match pool {
        DbPool::Sqlite(p) => {
            let row = sqlx::query(
                "SELECT u.*, (SELECT fm.family_id FROM family_members fm WHERE fm.user_id = u.id ORDER BY fm.id ASC LIMIT 1) AS family_id
                 FROM users u WHERE u.username = ?",
            )
            .bind(username)
            .fetch_optional(p)
            .await?;
            Ok(row.as_ref().map(map_user_sq))
        }
        DbPool::Postgres(p) => {
            let row = sqlx::query(
                "SELECT u.*, (SELECT fm.family_id FROM family_members fm WHERE fm.user_id = u.id ORDER BY fm.id ASC LIMIT 1) AS family_id
                 FROM users u WHERE u.username = $1",
            )
            .bind(username)
            .fetch_optional(p)
            .await?;
            Ok(row.as_ref().map(map_user_pg))
        }
    }
}

async fn find_user_by_google_id(
    pool: &DbPool,
    google_id: &str,
) -> Result<Option<UserRow>, sqlx::Error> {
    match pool {
        DbPool::Sqlite(p) => {
            let row = sqlx::query(
                "SELECT u.*, (SELECT fm.family_id FROM family_members fm WHERE fm.user_id = u.id ORDER BY fm.id ASC LIMIT 1) AS family_id
                 FROM users u WHERE u.google_id = ?",
            )
            .bind(google_id)
            .fetch_optional(p)
            .await?;
            Ok(row.as_ref().map(map_user_sq))
        }
        DbPool::Postgres(p) => {
            let row = sqlx::query(
                "SELECT u.*, (SELECT fm.family_id FROM family_members fm WHERE fm.user_id = u.id ORDER BY fm.id ASC LIMIT 1) AS family_id
                 FROM users u WHERE u.google_id = $1",
            )
            .bind(google_id)
            .fetch_optional(p)
            .await?;
            Ok(row.as_ref().map(map_user_pg))
        }
    }
}

async fn is_orphaned_member(pool: &DbPool, user: &UserRow) -> Result<bool, sqlx::Error> {
    if user.family_id.is_some() {
        return Ok(false);
    }
    let admin_count: i64 = match pool {
        DbPool::Sqlite(p) => {
            sqlx::query_scalar("SELECT COUNT(*) FROM families WHERE admin_id = ?")
                .bind(user.id)
                .fetch_one(p)
                .await?
        }
        DbPool::Postgres(p) => {
            sqlx::query_scalar("SELECT CAST(COUNT(*) AS BIGINT) FROM families WHERE admin_id = $1")
                .bind(user.id as i32)
                .fetch_one(p)
                .await?
        }
    };
    Ok(admin_count == 0)
}

async fn delete_user_row(pool: &DbPool, user_id: i64) -> Result<(), sqlx::Error> {
    match pool {
        DbPool::Sqlite(p) => {
            sqlx::query("DELETE FROM users WHERE id = ?")
                .bind(user_id)
                .execute(p)
                .await?;
        }
        DbPool::Postgres(p) => {
            sqlx::query("DELETE FROM users WHERE id = $1")
                .bind(user_id as i32)
                .execute(p)
                .await?;
        }
    }
    Ok(())
}

async fn insert_user(
    pool: &DbPool,
    username: &str,
    email: &str,
    password_hash: Option<&str>,
    role: &str,
    google_id: Option<&str>,
) -> Result<UserRow, sqlx::Error> {
    let now = Utc::now();
    match pool {
        DbPool::Sqlite(p) => {
            let res = sqlx::query(
                "INSERT INTO users (username, email, password_hash, role, google_id, created_at)
                 VALUES (?, ?, ?, ?, ?, ?)",
            )
            .bind(username)
            .bind(email)
            .bind(password_hash)
            .bind(role)
            .bind(google_id)
            .bind(now)
            .execute(p)
            .await?;
            Ok(UserRow {
                id: res.last_insert_rowid(),
                username: username.to_string(),
                email: email.to_string(),
                password_hash: password_hash.map(|s| s.to_string()),
                role: role.to_string(),
                google_id: google_id.map(|s| s.to_string()),
                created_at: now,
                current_token_jti: None,
                mobile_token_jti: None,
                family_id: None,
            })
        }
        DbPool::Postgres(p) => {
            let row = sqlx::query(
                "INSERT INTO users (username, email, password_hash, role, google_id, created_at)
                 VALUES ($1, $2, $3, $4, $5, $6) RETURNING id, created_at",
            )
            .bind(username)
            .bind(email)
            .bind(password_hash)
            .bind(role)
            .bind(google_id)
            .bind(now)
            .fetch_one(p)
            .await?;
            Ok(UserRow {
                id: pg_i64(&row, "id"),
                username: username.to_string(),
                email: email.to_string(),
                password_hash: password_hash.map(|s| s.to_string()),
                role: role.to_string(),
                google_id: google_id.map(|s| s.to_string()),
                created_at: pg_dt(&row, "created_at"),
                current_token_jti: None,
                mobile_token_jti: None,
                family_id: None,
            })
        }
    }
}

async fn create_default_family_for_admin(state: &AppState, user: &UserRow) -> AppResult<FamilyRow> {
    let family_id = random_family_id();
    let fam_name = format!("{}'s Family", user.username);
    let plaintext = generate_family_secret_code(&fam_name, 10);
    let hashed = hash_password(&plaintext).map_err(AppError::internal)?;
    let sha = hash_family_secret_code_lookup(&plaintext);
    // 5-minute ephemeral invite pass matching FamilyPage/ProfilePage countdown timer
    let expires_at = Utc::now() + Duration::minutes(5);
    let now = Utc::now();

    match &state.db {
        DbPool::Sqlite(p) => {
            sqlx::query(
                "INSERT INTO families (id, name, admin_id, secret_code_hash, secret_code_sha256, max_members, created_at, expires_at, storage_quota_bytes)
                 VALUES (?, ?, ?, ?, ?, 10, ?, ?, 524288000)",
            )
            .bind(&family_id)
            .bind(&fam_name)
            .bind(user.id)
            .bind(&hashed)
            .bind(&sha)
            .bind(now)
            .bind(expires_at)
            .execute(p)
            .await?;
            sqlx::query(
                "INSERT INTO family_members (family_id, user_id, role, joined_at) VALUES (?, ?, 'admin', ?)",
            )
            .bind(&family_id)
            .bind(user.id)
            .bind(now)
            .execute(p)
            .await?;
        }
        DbPool::Postgres(p) => {
            sqlx::query(
                "INSERT INTO families (id, name, admin_id, secret_code_hash, secret_code_sha256, max_members, created_at, expires_at, storage_quota_bytes)
                 VALUES ($1, $2, $3, $4, $5, 10, $6, $7, 524288000)",
            )
            .bind(&family_id)
            .bind(&fam_name)
            .bind(user.id as i32)
            .bind(&hashed)
            .bind(&sha)
            .bind(now)
            .bind(expires_at)
            .execute(p)
            .await?;
            sqlx::query(
                "INSERT INTO family_members (family_id, user_id, role, joined_at) VALUES ($1, $2, 'admin', $3)",
            )
            .bind(&family_id)
            .bind(user.id as i32)
            .bind(now)
            .execute(p)
            .await?;
        }
    }

    let mut fam = FamilyRow {
        id: family_id,
        name: fam_name,
        admin_id: user.id,
        secret_code_hash: hashed,
        secret_code_sha256: Some(sha),
        max_members: 10,
        created_at: now,
        expires_at: Some(expires_at),
        storage_provider: None,
        storage_config_raw: None,
        vault_folder_id: None,
        storage_quota_bytes: 524_288_000,
    };

    let _ = state
        .storage
        .initialize_family_storage(&state.db, &mut fam)
        .await;
    Ok(fam)
}

pub async fn find_family_by_secret_code_public(
    pool: &DbPool,
    secret_code: &str,
) -> Result<Option<FamilyRow>, sqlx::Error> {
    find_family_by_secret_code(pool, secret_code).await
}

async fn find_family_by_secret_code(
    pool: &DbPool,
    secret_code: &str,
) -> Result<Option<FamilyRow>, sqlx::Error> {
    let code_norm = secret_code.replace('-', "").to_uppercase();
    let sha = hash_family_secret_code_lookup(&code_norm);

    let fast = match pool {
        DbPool::Sqlite(p) => sqlx::query("SELECT * FROM families WHERE secret_code_sha256 = ?")
            .bind(&sha)
            .fetch_optional(p)
            .await?
            .as_ref()
            .map(map_family_sq),
        DbPool::Postgres(p) => sqlx::query("SELECT * FROM families WHERE secret_code_sha256 = $1")
            .bind(&sha)
            .fetch_optional(p)
            .await?
            .as_ref()
            .map(map_family_pg),
    };
    if fast.is_some() {
        return Ok(fast);
    }

    // Legacy bcrypt fallback with auto-upgrade to secret_code_sha256
    let legacy: Vec<FamilyRow> = match pool {
        DbPool::Sqlite(p) => sqlx::query("SELECT * FROM families WHERE secret_code_sha256 IS NULL")
            .fetch_all(p)
            .await?
            .iter()
            .map(map_family_sq)
            .collect(),
        DbPool::Postgres(p) => {
            sqlx::query("SELECT * FROM families WHERE secret_code_sha256 IS NULL")
                .fetch_all(p)
                .await?
                .iter()
                .map(map_family_pg)
                .collect()
        }
    };

    for f in legacy {
        if verify_password(&code_norm, &f.secret_code_hash) {
            match pool {
                DbPool::Sqlite(p) => {
                    let _ = sqlx::query("UPDATE families SET secret_code_sha256 = ? WHERE id = ?")
                        .bind(&sha)
                        .bind(&f.id)
                        .execute(p)
                        .await;
                }
                DbPool::Postgres(p) => {
                    let _ =
                        sqlx::query("UPDATE families SET secret_code_sha256 = $1 WHERE id = $2")
                            .bind(&sha)
                            .bind(&f.id)
                            .execute(p)
                            .await;
                }
            }
            return Ok(Some(f));
        }
    }
    Ok(None)
}

pub async fn register(
    State(state): State<AppState>,
    Json(body): Json<UserRegister>,
) -> AppResult<(StatusCode, Json<UserResponse>)> {
    validate_username(&body.username, false)?;
    let email = validate_email(&body.email)?;
    validate_password_strength(&body.password)?;

    if let Some(existing) = find_user_by_email(&state.db, &email, true).await? {
        if existing.role == "member" && is_orphaned_member(&state.db, &existing).await? {
            delete_user_row(&state.db, existing.id).await?;
        } else {
            return Err(AppError::bad_request(
                "A user with this email is already registered.",
            ));
        }
    }

    if let Some(existing_un) = find_user_by_username(&state.db, &body.username).await? {
        if existing_un.role == "member" && is_orphaned_member(&state.db, &existing_un).await? {
            delete_user_row(&state.db, existing_un.id).await?;
        } else {
            return Err(AppError::bad_request(
                "A user with this username is already registered.",
            ));
        }
    }

    let hashed = hash_password(&body.password).map_err(AppError::internal)?;
    let mut user = insert_user(
        &state.db,
        &body.username,
        &email,
        Some(&hashed),
        "admin",
        None,
    )
    .await?;
    let fam = create_default_family_for_admin(&state, &user).await?;
    user.family_id = Some(fam.id);

    let resp = build_user_response(&state.db, &user).await?;
    Ok((StatusCode::CREATED, Json(resp)))
}

pub async fn login(
    State(state): State<AppState>,
    headers: HeaderMap,
    ClientIp(ip): ClientIp,
    Json(creds): Json<UserLogin>,
) -> AppResult<Json<Value>> {
    check_login_rate_limit(&state, &ip).await?;
    let email = validate_email(&creds.email)?;

    let mut user = find_user_by_email(&state.db, &email, true)
        .await?
        .ok_or_else(|| AppError::UnauthorizedBearer("Incorrect email or password".to_string()))?;

    let Some(ref hash) = user.password_hash else {
        return Err(AppError::UnauthorizedBearer(
            "Account requires password setup. Please contact your family administrator."
                .to_string(),
        ));
    };

    if !verify_password(&creds.password, hash) {
        return Err(AppError::UnauthorizedBearer(
            "Incorrect email or password".to_string(),
        ));
    }

    resolve_active_family_and_role(&state.db, &mut user, None).await?;

    state
        .rate_limiter
        .reset_key(&format!("auth_login:{ip}"))
        .await;
    let client_type = detect_client_type(&headers);
    let token_res = issue_and_persist_session(&state, &user, client_type, &headers).await?;
    Ok(Json(token_res))
}

pub async fn google_verify(
    State(state): State<AppState>,
    headers: HeaderMap,
    ClientIp(ip): ClientIp,
    Json(verify_in): Json<GoogleAuthVerify>,
) -> AppResult<Json<Value>> {
    check_login_rate_limit(&state, &ip).await?;

    let id_token_str = verify_in.id_token.trim();
    if id_token_str.is_empty() {
        return Err(AppError::bad_request("Google ID token is required."));
    }

    let id_info: Value = if let Some(suffix) = id_token_str.strip_prefix("mock_google_") {
        // Security fix: gate mock Google tokens behind APP_ENV == "development"
        if !state.config.is_development() {
            return Err(AppError::unauthorized("Invalid Google ID token."));
        }
        let email_clean = if suffix.contains('@') {
            suffix.to_string()
        } else {
            format!("{suffix}@example.com")
        };
        let name_clean = email_clean
            .split('@')
            .next()
            .unwrap_or("User")
            .replace('.', " ");
        json!({
            "sub": format!("mock_gid_{suffix}"),
            "email": email_clean,
            "name": name_clean,
            "email_verified": "true"
        })
    } else {
        let resp = state
            .http_client
            .get("https://oauth2.googleapis.com/tokeninfo")
            .query(&[("id_token", id_token_str)])
            .timeout(std::time::Duration::from_secs(5))
            .send()
            .await
            .map_err(|e| {
                AppError::unauthorized(format!("Google token verification failed: {e}"))
            })?;
        if !resp.status().is_success() {
            return Err(AppError::unauthorized("Invalid Google ID token."));
        }
        let data: Value = resp
            .json()
            .await
            .map_err(|_| AppError::unauthorized("Invalid Google token response."))?;
        if !state.config.google_client_id.is_empty() {
            let aud = data.get("aud").and_then(|v| v.as_str()).unwrap_or("");
            if aud != state.config.google_client_id {
                return Err(AppError::unauthorized("Google token client ID mismatch."));
            }
        }
        data
    };

    let email_verified = match id_info.get("email_verified") {
        Some(Value::Bool(b)) => *b,
        Some(Value::String(s)) => s.eq_ignore_ascii_case("true") || s == "1",
        _ => false,
    };
    if !email_verified {
        return Err(AppError::bad_request(
            "Your Google email address is not verified by Google.",
        ));
    }

    let email = id_info
        .get("email")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| AppError::bad_request("Incomplete Google user profile claims."))?;
    let google_id = id_info
        .get("sub")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| AppError::bad_request("Incomplete Google user profile claims."))?;
    let name = id_info
        .get("name")
        .and_then(|v| v.as_str())
        .unwrap_or_else(|| email.split('@').next().unwrap_or("User"));

    let mut user = find_user_by_google_id(&state.db, google_id).await?;
    if user.is_none() {
        if let Some(mut existing) = find_user_by_email(&state.db, email, true).await? {
            match &state.db {
                DbPool::Sqlite(p) => {
                    let _ = sqlx::query("UPDATE users SET google_id = ? WHERE id = ?")
                        .bind(google_id)
                        .bind(existing.id)
                        .execute(p)
                        .await;
                }
                DbPool::Postgres(p) => {
                    let _ = sqlx::query("UPDATE users SET google_id = $1 WHERE id = $2")
                        .bind(google_id)
                        .bind(existing.id as i32)
                        .execute(p)
                        .await;
                }
            }
            existing.google_id = Some(google_id.to_string());
            user = Some(existing);
        }
    }

    let user = match user {
        Some(mut u) => {
            if let Some(invite) = verify_in.invite_code.as_deref().filter(|s| !s.is_empty()) {
                let matched = find_family_by_secret_code(&state.db, invite)
                    .await?
                    .ok_or_else(|| AppError::bad_request("Invalid family secret code."))?;
                if let Some(exp) = matched.expires_at {
                    if exp < Utc::now() {
                        return Err(AppError::bad_request("Family secret code has expired."));
                    }
                }
                match insert_family_member_with_limits(
                    &state.db,
                    &matched.id,
                    u.id,
                    "member",
                    matched.max_members,
                )
                .await?
                {
                    InsertMemberOutcome::Inserted => {
                        u.role = "member".to_string();
                        u.family_id = Some(matched.id.clone());
                        state.caches.invalidate_family(&matched.id);
                    }
                    InsertMemberOutcome::AlreadyMember(role) => {
                        u.role = role;
                        u.family_id = Some(matched.id.clone());
                    }
                    InsertMemberOutcome::FamilyFull => {
                        return Err(AppError::forbidden("This family vault is full."));
                    }
                    InsertMemberOutcome::UserLimitReached => {
                        return Err(AppError::bad_request(format!(
                            "You can only belong to {MAX_FAMILIES_PER_USER} different families. Leave a family before joining another one."
                        )));
                    }
                }
            } else {
                resolve_active_family_and_role(&state.db, &mut u, None).await?;
            }
            u
        }
        None => {
            let clean_base: String = name
                .replace(' ', "_")
                .to_ascii_lowercase()
                .chars()
                .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
                .take(15)
                .collect();
            let base = if clean_base.len() < 3 {
                format!("user_{}", &uuid::Uuid::new_v4().simple().to_string()[..4])
            } else {
                clean_base
            };
            let mut username = base.clone();
            let mut attempts = 0;
            while find_user_by_username(&state.db, &username).await?.is_some() {
                attempts += 1;
                if attempts > 10 {
                    username = format!("u_{}", &uuid::Uuid::new_v4().simple().to_string()[..12]);
                    break;
                }
                let prefix: String = base.chars().take(14).collect();
                username = format!(
                    "{prefix}_{}",
                    &uuid::Uuid::new_v4().simple().to_string()[..4]
                );
            }

            if let Some(invite) = verify_in.invite_code.as_deref().filter(|s| !s.is_empty()) {
                let matched = find_family_by_secret_code(&state.db, invite)
                    .await?
                    .ok_or_else(|| AppError::bad_request("Invalid family secret code."))?;
                if let Some(exp) = matched.expires_at {
                    if exp < Utc::now() {
                        return Err(AppError::bad_request("Family secret code has expired."));
                    }
                }
                let count = family_member_count(&state.db, &matched.id).await?;
                if count >= matched.max_members {
                    return Err(AppError::forbidden("This family vault is full."));
                }
                let mut u =
                    insert_user(&state.db, &username, email, None, "member", Some(google_id))
                        .await?;
                insert_family_member(&state.db, &matched.id, u.id, "member").await?;
                u.family_id = Some(matched.id);
                u
            } else {
                let mut u =
                    insert_user(&state.db, &username, email, None, "admin", Some(google_id))
                        .await?;
                let fam = create_default_family_for_admin(&state, &u).await?;
                u.family_id = Some(fam.id);
                u
            }
        }
    };

    state
        .rate_limiter
        .reset_key(&format!("auth_login:{ip}"))
        .await;
    let client_type = detect_client_type(&headers);
    let token_res = issue_and_persist_session(&state, &user, client_type, &headers).await?;
    Ok(Json(token_res))
}

async fn issue_join_family_otp(
    state: &AppState,
    ip: &str,
    email_lower: &str,
    family: &FamilyRow,
    requested_username: Option<&str>,
) -> AppResult<()> {
    let ip_limited = state
        .rate_limiter
        .is_rate_limited(&format!("join_otp_req_ip:{ip}"), 5, 600, true)
        .await;
    let em_limited = state
        .rate_limiter
        .is_rate_limited(&format!("join_otp_req_email:{email_lower}"), 3, 600, true)
        .await;
    if ip_limited || em_limited {
        return Err(AppError::too_many(
            "Too many verification code requests. Please wait 10 minutes before trying again.",
        ));
    }

    let otp = random_otp_6();
    let otp_hash = hash_join_otp_code(&otp, email_lower, &family.id, &state.config.jwt_secret);
    let expires_at = Utc::now() + Duration::minutes(10);
    let now = Utc::now();

    match &state.db {
        DbPool::Sqlite(p) => {
            sqlx::query(
                "UPDATE family_join_otps SET is_used = 1 WHERE LOWER(email) = LOWER(?) AND family_id = ? AND is_used = 0",
            )
            .bind(email_lower)
            .bind(&family.id)
            .execute(p)
            .await?;
            sqlx::query(
                "INSERT INTO family_join_otps (email, family_id, requested_username, otp_code_hash, expires_at, created_at, is_used)
                 VALUES (?, ?, ?, ?, ?, ?, 0)",
            )
            .bind(email_lower)
            .bind(&family.id)
            .bind(requested_username)
            .bind(&otp_hash)
            .bind(expires_at)
            .bind(now)
            .execute(p)
            .await?;
        }
        DbPool::Postgres(p) => {
            sqlx::query(
                "UPDATE family_join_otps SET is_used = true WHERE LOWER(email) = LOWER($1) AND family_id = $2 AND is_used = false",
            )
            .bind(email_lower)
            .bind(&family.id)
            .execute(p)
            .await?;
            sqlx::query(
                "INSERT INTO family_join_otps (email, family_id, requested_username, otp_code_hash, expires_at, created_at, is_used)
                 VALUES ($1, $2, $3, $4, $5, $6, false)",
            )
            .bind(email_lower)
            .bind(&family.id)
            .bind(requested_username)
            .bind(&otp_hash)
            .bind(expires_at)
            .bind(now)
            .execute(p)
            .await?;
        }
    }

    let cfg = state.config.clone();
    let http = state.http_client.clone();
    let to_email = email_lower.to_string();
    let fam_name = family.name.clone();
    tokio::spawn(async move {
        send_join_family_otp_email(&cfg, &http, &to_email, &otp, &fam_name).await;
    });
    Ok(())
}

async fn get_latest_active_join_otp(
    pool: &DbPool,
    email_lower: &str,
    family_id: &str,
) -> Result<Option<(i64, String)>, sqlx::Error> {
    let now = Utc::now();
    match pool {
        DbPool::Sqlite(p) => {
            let rows = sqlx::query(
                "SELECT id, otp_code_hash, expires_at FROM family_join_otps
                 WHERE LOWER(email) = LOWER(?) AND family_id = ? AND is_used = 0
                 ORDER BY id DESC LIMIT 10",
            )
            .bind(email_lower)
            .bind(family_id)
            .fetch_all(p)
            .await?;
            for r in rows {
                if sq_dt(&r, "expires_at") > now {
                    return Ok(Some((r.get("id"), r.get("otp_code_hash"))));
                }
            }
            Ok(None)
        }
        DbPool::Postgres(p) => {
            let row = sqlx::query(
                "SELECT id, otp_code_hash FROM family_join_otps
                 WHERE LOWER(email) = LOWER($1) AND family_id = $2 AND is_used = false AND expires_at > $3
                 ORDER BY id DESC LIMIT 1",
            )
            .bind(email_lower)
            .bind(family_id)
            .bind(now)
            .fetch_optional(p)
            .await?;
            Ok(row.map(|r| (pg_i64(&r, "id"), r.get("otp_code_hash"))))
        }
    }
}

async fn consume_join_otps(pool: &DbPool, email_lower: &str, family_id: &str) {
    match pool {
        DbPool::Sqlite(p) => {
            let _ = sqlx::query(
                "UPDATE family_join_otps SET is_used = 1 WHERE LOWER(email) = LOWER(?) AND family_id = ? AND is_used = 0",
            )
            .bind(email_lower)
            .bind(family_id)
            .execute(p)
            .await;
        }
        DbPool::Postgres(p) => {
            let _ = sqlx::query(
                "UPDATE family_join_otps SET is_used = true WHERE LOWER(email) = LOWER($1) AND family_id = $2 AND is_used = false",
            )
            .bind(email_lower)
            .bind(family_id)
            .execute(p)
            .await;
        }
    }
}

pub async fn family_login(
    State(state): State<AppState>,
    headers: HeaderMap,
    ClientIp(ip): ClientIp,
    Json(login_in): Json<FamilyLogin>,
) -> AppResult<Response> {
    check_login_rate_limit(&state, &ip).await?;
    validate_username(&login_in.username, false)?;
    let email = validate_email(&login_in.email)?;
    let email_lower = email.to_ascii_lowercase();
    let provided_password = login_in
        .password
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let sc_trim = login_in.secret_code.trim();
    let sc_len = sc_trim.chars().count();
    if !(8..=12).contains(&sc_len) {
        return Err(AppError::UnprocessableEntity(
            "secret_code must be between 8 and 12 characters".to_string(),
        ));
    }

    let matched = find_family_by_secret_code(&state.db, sc_trim)
        .await?
        .ok_or_else(|| {
            AppError::unauthorized("Invalid secret code. Please check with your family admin.")
        })?;

    if let Some(exp) = matched.expires_at {
        if exp < Utc::now() {
            return Err(AppError::unauthorized(
                "This family code has expired. Ask your admin to generate a new one.",
            ));
        }
    }

    let user = if let Some(mut existing) = find_user_by_email(&state.db, &email, true).await? {
        let existing_role_in_target =
            get_user_membership_role(&state.db, &matched.id, existing.id).await?;
        let already_member = existing_role_in_target.is_some();

        if let Some(pw) = provided_password {
            // Optional password path: still verifies password ownership, adds up to 3 families without deleting existing vaults.
            let Some(pw_hash) = existing.password_hash.as_deref() else {
                return Err(AppError::unauthorized(
                    "This email does not have a password set yet. Leave the password field blank to verify with a 6-digit email code (or use 'Join with Google').",
                ));
            };
            if !verify_password(pw, pw_hash) {
                return Err(AppError::unauthorized(
                    "Incorrect password for the existing account. Leave it blank to verify with an email code instead.",
                ));
            }
            match insert_family_member_with_limits(
                &state.db,
                &matched.id,
                existing.id,
                "member",
                matched.max_members,
            )
            .await?
            {
                InsertMemberOutcome::Inserted => {
                    existing.role = "member".to_string();
                    existing.family_id = Some(matched.id.clone());
                    state.caches.invalidate_family(&matched.id);
                }
                InsertMemberOutcome::AlreadyMember(role) => {
                    existing.role = role;
                    existing.family_id = Some(matched.id.clone());
                }
                InsertMemberOutcome::FamilyFull => {
                    return Err(AppError::forbidden(
                        "This family is full. Contact your family admin.",
                    ));
                }
                InsertMemberOutcome::UserLimitReached => {
                    return Err(AppError::bad_request(format!(
                        "You can only belong to {MAX_FAMILIES_PER_USER} different families. Leave a family before joining another one."
                    )));
                }
            }
            existing
        } else {
            // Passwordless join for an already-registered email:
            // Check capacity & 3-family cap up front, then send a 6-digit OTP to prove email ownership
            // and prevent account takeover of the user's other family vaults.
            if !already_member {
                let current_members = family_member_count(&state.db, &matched.id).await?;
                if current_members >= matched.max_members {
                    return Err(AppError::forbidden(
                        "This family is full. Contact your family admin.",
                    ));
                }
                let joined_count = count_user_families(&state.db, existing.id).await?;
                if joined_count >= MAX_FAMILIES_PER_USER {
                    return Err(AppError::bad_request(format!(
                        "You can only belong to {MAX_FAMILIES_PER_USER} different families. Sign in and leave a family before joining another one."
                    )));
                }
            }

            issue_join_family_otp(
                &state,
                &ip,
                &email_lower,
                &matched,
                Some(login_in.username.trim()),
            )
            .await?;

            let detail = if already_member {
                format!(
                    "We sent a 6-digit verification code to {}. Enter it below to open {} without a password.",
                    email_lower, matched.name
                )
            } else {
                format!(
                    "We sent a 6-digit verification code to {}. Enter it below to join {} without a password.",
                    email_lower, matched.name
                )
            };

            return Ok((
                StatusCode::UNAUTHORIZED,
                Json(json!({
                    "detail": detail,
                    "otp_required": true,
                    "email": email_lower,
                    "family_name": matched.name,
                    "already_member": already_member,
                    "has_password": existing.password_hash.is_some(),
                    "has_google": existing.google_id.is_some()
                })),
            )
                .into_response());
        }
    } else {
        // Brand-new email: join immediately with no password required.
        let current_members = family_member_count(&state.db, &matched.id).await?;
        if current_members >= matched.max_members {
            return Err(AppError::forbidden(
                "This family is full. Contact your family admin.",
            ));
        }
        if let Some(pw) = provided_password {
            validate_password_strength(pw)?;
        }
        if let Some(other) = find_user_by_username(&state.db, &login_in.username).await? {
            if other.role == "member" && is_orphaned_member(&state.db, &other).await? {
                delete_user_row(&state.db, other.id).await?;
            } else {
                return Err(AppError::bad_request(
                    "A user with this username is already registered. Please choose a different name.",
                ));
            }
        }
        let hashed = match provided_password {
            Some(pw) => Some(hash_password(pw).map_err(AppError::internal)?),
            None => None,
        };
        let mut created = insert_user(
            &state.db,
            &login_in.username,
            &email,
            hashed.as_deref(),
            "member",
            None,
        )
        .await?;
        match insert_family_member_with_limits(
            &state.db,
            &matched.id,
            created.id,
            "member",
            matched.max_members,
        )
        .await?
        {
            InsertMemberOutcome::Inserted | InsertMemberOutcome::AlreadyMember(_) => {
                created.family_id = Some(matched.id.clone());
                created.role = "member".to_string();
                state.caches.invalidate_family(&matched.id);
            }
            InsertMemberOutcome::FamilyFull => {
                let _ = delete_user_row(&state.db, created.id).await;
                return Err(AppError::forbidden(
                    "This family is full. Contact your family admin.",
                ));
            }
            InsertMemberOutcome::UserLimitReached => {
                let _ = delete_user_row(&state.db, created.id).await;
                return Err(AppError::bad_request(format!(
                    "You can only belong to {MAX_FAMILIES_PER_USER} different families. Leave a family before joining another one."
                )));
            }
        }
        created
    };

    state
        .rate_limiter
        .reset_key(&format!("auth_login:{ip}"))
        .await;
    let client_type = detect_client_type(&headers);
    let token_res = issue_and_persist_session(&state, &user, client_type, &headers).await?;
    Ok((StatusCode::OK, Json(token_res)).into_response())
}

pub async fn family_login_verify_otp(
    State(state): State<AppState>,
    headers: HeaderMap,
    ClientIp(ip): ClientIp,
    Json(body): Json<FamilyJoinOtpVerify>,
) -> AppResult<Json<Value>> {
    let email = validate_email(&body.email)?;
    let email_lower = email.to_ascii_lowercase();
    if body.otp_code.len() != 6 || !body.otp_code.chars().all(|c| c.is_ascii_digit()) {
        return Err(AppError::UnprocessableEntity(
            "otp_code must be exactly 6 digits".to_string(),
        ));
    }
    let sc_trim = body.secret_code.trim();
    let sc_len = sc_trim.chars().count();
    if !(8..=12).contains(&sc_len) {
        return Err(AppError::UnprocessableEntity(
            "secret_code must be between 8 and 12 characters".to_string(),
        ));
    }

    let ip_lim = state
        .rate_limiter
        .is_rate_limited(&format!("join_otp_ver_ip:{ip}"), 10, 600, true)
        .await;
    let em_lim = state
        .rate_limiter
        .is_rate_limited(&format!("join_otp_ver_email:{email_lower}"), 5, 600, true)
        .await;
    if ip_lim || em_lim {
        return Err(AppError::too_many(
            "Too many verification attempts. Please try again in 10 minutes.",
        ));
    }

    let matched = find_family_by_secret_code(&state.db, sc_trim)
        .await?
        .ok_or_else(|| {
            AppError::unauthorized("Invalid secret code. Please check with your family admin.")
        })?;
    if let Some(exp) = matched.expires_at {
        if exp < Utc::now() {
            return Err(AppError::unauthorized(
                "This family code has expired. Ask your admin to generate a new one.",
            ));
        }
    }

    let Some((_, otp_hash)) =
        get_latest_active_join_otp(&state.db, &email_lower, &matched.id).await?
    else {
        return Err(AppError::bad_request(
            "Invalid or expired verification code.",
        ));
    };

    if !verify_join_otp_code(
        &body.otp_code,
        &email_lower,
        &matched.id,
        &otp_hash,
        &state.config.jwt_secret,
    ) {
        return Err(AppError::bad_request(
            "Invalid or expired verification code.",
        ));
    }

    let mut user = find_user_by_email(&state.db, &email, true)
        .await?
        .ok_or_else(|| AppError::not_found("User account not found."))?;

    match insert_family_member_with_limits(
        &state.db,
        &matched.id,
        user.id,
        "member",
        matched.max_members,
    )
    .await?
    {
        InsertMemberOutcome::Inserted => {
            user.family_id = Some(matched.id.clone());
            user.role = "member".to_string();
            state.caches.invalidate_family(&matched.id);
        }
        InsertMemberOutcome::AlreadyMember(role) => {
            user.family_id = Some(matched.id.clone());
            user.role = role;
        }
        InsertMemberOutcome::FamilyFull => {
            return Err(AppError::forbidden(
                "This family is full. Contact your family admin.",
            ));
        }
        InsertMemberOutcome::UserLimitReached => {
            return Err(AppError::bad_request(format!(
                "You can only belong to {MAX_FAMILIES_PER_USER} different families. Leave a family before joining another one."
            )));
        }
    }

    consume_join_otps(&state.db, &email_lower, &matched.id).await;
    state
        .rate_limiter
        .reset_key(&format!("auth_login:{ip}"))
        .await;
    state
        .rate_limiter
        .reset_key(&format!("join_otp_ver_email:{email_lower}"))
        .await;

    let client_type = detect_client_type(&headers);
    let token_res = issue_and_persist_session(&state, &user, client_type, &headers).await?;
    Ok(Json(token_res))
}

pub async fn family_login_resend_otp(
    State(state): State<AppState>,
    ClientIp(ip): ClientIp,
    Json(body): Json<FamilyJoinOtpResend>,
) -> AppResult<Json<Value>> {
    let email = validate_email(&body.email)?;
    let email_lower = email.to_ascii_lowercase();
    let sc_trim = body.secret_code.trim();
    let sc_len = sc_trim.chars().count();
    if !(8..=12).contains(&sc_len) {
        return Err(AppError::UnprocessableEntity(
            "secret_code must be between 8 and 12 characters".to_string(),
        ));
    }

    let matched = find_family_by_secret_code(&state.db, sc_trim)
        .await?
        .ok_or_else(|| {
            AppError::unauthorized("Invalid secret code. Please check with your family admin.")
        })?;
    if let Some(exp) = matched.expires_at {
        if exp < Utc::now() {
            return Err(AppError::unauthorized(
                "This family code has expired. Ask your admin to generate a new one.",
            ));
        }
    }

    let existing = find_user_by_email(&state.db, &email, true)
        .await?
        .ok_or_else(|| AppError::bad_request("No registered account found for that email."))?;
    let already_member = get_user_membership_role(&state.db, &matched.id, existing.id)
        .await?
        .is_some();

    if !already_member {
        let current_members = family_member_count(&state.db, &matched.id).await?;
        if current_members >= matched.max_members {
            return Err(AppError::forbidden(
                "This family is full. Contact your family admin.",
            ));
        }
        if count_user_families(&state.db, existing.id).await? >= MAX_FAMILIES_PER_USER {
            return Err(AppError::bad_request(format!(
                "You can only belong to {MAX_FAMILIES_PER_USER} different families. Leave a family before joining another one."
            )));
        }
    }

    issue_join_family_otp(&state, &ip, &email_lower, &matched, None).await?;
    Ok(Json(json!({
        "message": format!("A fresh 6-digit verification code was sent to {email_lower}."),
        "email": email_lower,
        "family_name": matched.name
    })))
}

pub async fn forgot_password_request(
    State(state): State<AppState>,
    ClientIp(ip): ClientIp,
    Json(body): Json<PasswordResetRequest>,
) -> AppResult<Json<Value>> {
    let email = validate_email(&body.email)?.to_ascii_lowercase();

    let ip_limited = state
        .rate_limiter
        .is_rate_limited(&format!("otp_req_ip:{ip}"), 3, 600, true)
        .await;
    let em_limited = state
        .rate_limiter
        .is_rate_limited(&format!("otp_req_email:{email}"), 3, 600, true)
        .await;
    if ip_limited || em_limited {
        return Err(AppError::too_many(
            "Too many password reset requests. Please try again in 10 minutes.",
        ));
    }

    let generic_msg = json!({
        "message": "If the email is registered, a password reset OTP has been sent."
    });

    if find_user_by_email(&state.db, &email, true)
        .await?
        .is_none()
    {
        return Ok(Json(generic_msg));
    }

    let otp = random_otp_6();
    let otp_hash = hash_otp_code(&otp, &state.config.jwt_secret);
    let expires_at = Utc::now() + Duration::minutes(10);
    let now = Utc::now();

    match &state.db {
        DbPool::Sqlite(p) => {
            sqlx::query(
                "INSERT INTO password_reset_otps (email, otp_code, otp_code_hash, expires_at, created_at, is_used)
                 VALUES (?, NULL, ?, ?, ?, 0)",
            )
            .bind(&email)
            .bind(&otp_hash)
            .bind(expires_at)
            .bind(now)
            .execute(p)
            .await?;
        }
        DbPool::Postgres(p) => {
            sqlx::query(
                "INSERT INTO password_reset_otps (email, otp_code, otp_code_hash, expires_at, created_at, is_used)
                 VALUES ($1, NULL, $2, $3, $4, false)",
            )
            .bind(&email)
            .bind(&otp_hash)
            .bind(expires_at)
            .bind(now)
            .execute(p)
            .await?;
        }
    }

    let cfg = state.config.clone();
    let http = state.http_client.clone();
    let email_clone = email.clone();
    tokio::spawn(async move {
        send_otp_email(&cfg, &http, &email_clone, &otp).await;
    });

    Ok(Json(generic_msg))
}

async fn get_latest_active_otp(
    pool: &DbPool,
    email: &str,
) -> Result<Option<(i64, Option<String>, Option<String>)>, sqlx::Error> {
    let now = Utc::now();
    match pool {
        DbPool::Sqlite(p) => {
            let row = sqlx::query(
                "SELECT id, otp_code_hash, otp_code, expires_at FROM password_reset_otps
                 WHERE email = ? AND is_used = 0 ORDER BY created_at DESC, id DESC LIMIT 10",
            )
            .bind(email)
            .fetch_all(p)
            .await?;
            for r in row {
                let exp = sq_dt(&r, "expires_at");
                if exp > now {
                    return Ok(Some((
                        r.get("id"),
                        r.try_get("otp_code_hash").ok().flatten(),
                        r.try_get("otp_code").ok().flatten(),
                    )));
                }
            }
            Ok(None)
        }
        DbPool::Postgres(p) => {
            let row = sqlx::query(
                "SELECT id, otp_code_hash, otp_code FROM password_reset_otps
                 WHERE email = $1 AND is_used = false AND expires_at > $2
                 ORDER BY created_at DESC, id DESC LIMIT 1",
            )
            .bind(email)
            .bind(now)
            .fetch_optional(p)
            .await?;
            Ok(row.map(|r| {
                (
                    pg_i64(&r, "id"),
                    r.try_get("otp_code_hash").ok().flatten(),
                    r.try_get("otp_code").ok().flatten(),
                )
            }))
        }
    }
}

pub async fn forgot_password_verify(
    State(state): State<AppState>,
    ClientIp(ip): ClientIp,
    Json(body): Json<PasswordResetVerify>,
) -> AppResult<Json<Value>> {
    let email = validate_email(&body.email)?.to_ascii_lowercase();
    if body.otp_code.len() != 6 || !body.otp_code.chars().all(|c| c.is_ascii_digit()) {
        return Err(AppError::UnprocessableEntity(
            "otp_code must be exactly 6 digits".to_string(),
        ));
    }

    let ip_lim = state
        .rate_limiter
        .is_rate_limited(&format!("otp_ver_ip:{ip}"), 5, 600, true)
        .await;
    let em_lim = state
        .rate_limiter
        .is_rate_limited(&format!("otp_ver_email:{email}"), 5, 600, true)
        .await;
    if ip_lim || em_lim {
        return Err(AppError::too_many(
            "Too many verification attempts. Please try again in 10 minutes.",
        ));
    }

    let Some((_, hash, legacy)) = get_latest_active_otp(&state.db, &email).await? else {
        return Err(AppError::bad_request(
            "Invalid or expired verification code.",
        ));
    };
    if !verify_otp_code(
        &body.otp_code,
        hash.as_deref(),
        legacy.as_deref(),
        &state.config.jwt_secret,
    ) {
        return Err(AppError::bad_request(
            "Invalid or expired verification code.",
        ));
    }

    Ok(Json(json!({ "message": "Verification code is valid." })))
}

pub async fn forgot_password_reset(
    State(state): State<AppState>,
    ClientIp(ip): ClientIp,
    Json(body): Json<PasswordResetConfirm>,
) -> AppResult<Json<Value>> {
    let email = validate_email(&body.email)?.to_ascii_lowercase();
    if body.otp_code.len() != 6 || !body.otp_code.chars().all(|c| c.is_ascii_digit()) {
        return Err(AppError::UnprocessableEntity(
            "otp_code must be exactly 6 digits".to_string(),
        ));
    }
    validate_password_strength(&body.new_password)?;

    let ip_lim = state
        .rate_limiter
        .is_rate_limited(&format!("otp_res_ip:{ip}"), 5, 600, true)
        .await;
    let em_lim = state
        .rate_limiter
        .is_rate_limited(&format!("otp_res_email:{email}"), 5, 600, true)
        .await;
    if ip_lim || em_lim {
        return Err(AppError::too_many(
            "Too many verification attempts. Please try again in 10 minutes.",
        ));
    }

    let Some((otp_id, hash, legacy)) = get_latest_active_otp(&state.db, &email).await? else {
        return Err(AppError::bad_request(
            "Invalid or expired verification code.",
        ));
    };
    if !verify_otp_code(
        &body.otp_code,
        hash.as_deref(),
        legacy.as_deref(),
        &state.config.jwt_secret,
    ) {
        return Err(AppError::bad_request(
            "Invalid or expired verification code.",
        ));
    }

    let user = find_user_by_email(&state.db, &email, true)
        .await?
        .ok_or_else(|| AppError::not_found("User account not found."))?;
    let new_hash = hash_password(&body.new_password).map_err(AppError::internal)?;

    // Security fix: revoke ALL persistent sessions + legacy web/mobile JTIs into revoked_tokens
    let _ = revoke_all_user_sessions(&state.db, user.id).await;
    for jti in [
        user.current_token_jti.as_deref(),
        user.mobile_token_jti.as_deref(),
    ]
    .into_iter()
    .flatten()
    {
        match &state.db {
            DbPool::Sqlite(p) => {
                let _ = sqlx::query("INSERT OR IGNORE INTO revoked_tokens (jti) VALUES (?)")
                    .bind(jti)
                    .execute(p)
                    .await;
            }
            DbPool::Postgres(p) => {
                let _ = sqlx::query(
                    "INSERT INTO revoked_tokens (jti) VALUES ($1) ON CONFLICT (jti) DO NOTHING",
                )
                .bind(jti)
                .execute(p)
                .await;
            }
        }
    }

    match &state.db {
        DbPool::Sqlite(p) => {
            sqlx::query(
                "UPDATE users SET password_hash = ?, current_token_jti = NULL, mobile_token_jti = NULL WHERE id = ?",
            )
            .bind(&new_hash)
            .bind(user.id)
            .execute(p)
            .await?;
            sqlx::query("UPDATE password_reset_otps SET is_used = 1 WHERE id = ?")
                .bind(otp_id)
                .execute(p)
                .await?;
        }
        DbPool::Postgres(p) => {
            sqlx::query(
                "UPDATE users SET password_hash = $1, current_token_jti = NULL, mobile_token_jti = NULL WHERE id = $2",
            )
            .bind(&new_hash)
            .bind(user.id as i32)
            .execute(p)
            .await?;
            sqlx::query("UPDATE password_reset_otps SET is_used = true WHERE id = $1")
                .bind(otp_id as i32)
                .execute(p)
                .await?;
        }
    }

    Ok(Json(json!({
        "message": "Password has been successfully reset. Please log in with your new password."
    })))
}

pub async fn get_me(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> AppResult<Json<UserResponse>> {
    let user = require_session(&state, &headers).await?;
    let resp = build_user_response(&state.db, &user).await?;
    Ok(Json(resp))
}

pub async fn update_profile(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<UserProfileUpdate>,
) -> AppResult<Json<UserResponse>> {
    let mut user = require_session(&state, &headers).await?;

    if let Some(ref uname) = body.username {
        validate_username(uname, true)?;
        if let Some(conflict) = find_user_by_username(&state.db, uname).await? {
            if conflict.id != user.id {
                return Err(AppError::bad_request("This username is already taken."));
            }
        }
        match &state.db {
            DbPool::Sqlite(p) => {
                sqlx::query("UPDATE users SET username = ? WHERE id = ?")
                    .bind(uname)
                    .bind(user.id)
                    .execute(p)
                    .await?;
            }
            DbPool::Postgres(p) => {
                sqlx::query("UPDATE users SET username = $1 WHERE id = $2")
                    .bind(uname)
                    .bind(user.id as i32)
                    .execute(p)
                    .await?;
            }
        }
        user.username = uname.clone();
    }

    if let Some(ref pw) = body.password {
        validate_password_strength(pw)?;
        let hashed = hash_password(pw).map_err(AppError::internal)?;
        match &state.db {
            DbPool::Sqlite(p) => {
                sqlx::query("UPDATE users SET password_hash = ? WHERE id = ?")
                    .bind(&hashed)
                    .bind(user.id)
                    .execute(p)
                    .await?;
            }
            DbPool::Postgres(p) => {
                sqlx::query("UPDATE users SET password_hash = $1 WHERE id = $2")
                    .bind(&hashed)
                    .bind(user.id as i32)
                    .execute(p)
                    .await?;
            }
        }
        user.password_hash = Some(hashed);
    }

    let resp = build_user_response(&state.db, &user).await?;
    Ok(Json(resp))
}

pub async fn logout(State(state): State<AppState>, headers: HeaderMap) -> AppResult<Json<Value>> {
    let user = require_session(&state, &headers).await?;
    if let Some(tok) = extract_bearer_token(&headers) {
        if let Ok(claims) =
            crate::crypto::decode_token(&tok, &state.config.jwt_secret, &state.config.jwt_algorithm)
        {
            if let Some(ref sid) = claims.sid {
                let _ = revoke_user_session(&state.db, sid, user.id).await;
            }
            if let Some(jti) = claims.jti {
                match &state.db {
                    DbPool::Sqlite(p) => {
                        let _ =
                            sqlx::query("INSERT OR IGNORE INTO revoked_tokens (jti) VALUES (?)")
                                .bind(&jti)
                                .execute(p)
                                .await;
                    }
                    DbPool::Postgres(p) => {
                        let _ = sqlx::query("INSERT INTO revoked_tokens (jti) VALUES ($1) ON CONFLICT (jti) DO NOTHING")
                            .bind(&jti)
                            .execute(p)
                            .await;
                    }
                }
                let client_type = claims.client_type.as_deref().unwrap_or("web");
                if client_type == "mobile" && user.mobile_token_jti.as_deref() == Some(&jti) {
                    let _ = set_user_jti(&state.db, user.id, "mobile", None).await;
                } else if client_type != "mobile" && user.current_token_jti.as_deref() == Some(&jti)
                {
                    let _ = set_user_jti(&state.db, user.id, "web", None).await;
                }
            }
        }
    }
    Ok(Json(json!({ "message": "Logged out successfully" })))
}

pub async fn family_member_count(pool: &DbPool, family_id: &str) -> Result<i64, sqlx::Error> {
    match pool {
        DbPool::Sqlite(p) => {
            sqlx::query_scalar("SELECT COUNT(*) FROM family_members WHERE family_id = ?")
                .bind(family_id)
                .fetch_one(p)
                .await
        }
        DbPool::Postgres(p) => {
            sqlx::query_scalar(
                "SELECT CAST(COUNT(*) AS BIGINT) FROM family_members WHERE family_id = $1",
            )
            .bind(family_id)
            .fetch_one(p)
            .await
        }
    }
}

pub async fn insert_family_member(
    pool: &DbPool,
    family_id: &str,
    user_id: i64,
    role: &str,
) -> Result<(), sqlx::Error> {
    let now = Utc::now();
    match pool {
        DbPool::Sqlite(p) => {
            sqlx::query(
                "INSERT INTO family_members (family_id, user_id, role, joined_at) VALUES (?, ?, ?, ?)",
            )
            .bind(family_id)
            .bind(user_id)
            .bind(role)
            .bind(now)
            .execute(p)
            .await?;
        }
        DbPool::Postgres(p) => {
            sqlx::query(
                "INSERT INTO family_members (family_id, user_id, role, joined_at) VALUES ($1, $2, $3, $4)",
            )
            .bind(family_id)
            .bind(user_id as i32)
            .bind(role)
            .bind(now)
            .execute(p)
            .await?;
        }
    }
    Ok(())
}

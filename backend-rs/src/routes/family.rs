use crate::crypto::{hash_family_secret_code_lookup, hash_password};
use crate::db::models::MAX_FAMILIES_PER_USER;
use crate::db::repo::{
    build_user_response, compute_family_storage_summary, count_user_families, get_family_by_id,
    get_user_by_id, get_user_membership_role, insert_family_member_with_limits,
    list_storage_accounts, list_user_families, map_family_pg, map_family_sq, pg_dt, pg_i64,
    resolve_active_family_and_role, revoke_all_user_sessions, set_session_active_family, sq_dt,
    InsertMemberOutcome,
};
use crate::db::DbPool;
use crate::error::{AppError, AppResult};
use crate::middleware::auth::{extract_bearer_token, require_admin, require_session};
use crate::routes::auth::{
    family_member_count, find_family_by_secret_code_public, insert_family_member,
};
use crate::state::AppState;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use chrono::{Duration, Utc};
use rand::Rng;
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::Row;
use std::collections::HashMap;

#[derive(Debug, Deserialize)]
pub struct FamilySetup {
    pub name: String,
    pub max_members: i64,
}

#[derive(Debug, Deserialize)]
pub struct FamilyJoinRequest {
    pub secret_code: String,
}

#[derive(Debug, Deserialize)]
pub struct FamilySwitchRequest {
    pub family_id: String,
}

#[derive(Debug, Deserialize)]
pub struct FamilyLeaveRequest {
    pub family_id: Option<String>,
}

pub fn generate_family_secret_code(family_name: &str, max_members: i64) -> String {
    let letters: String = family_name
        .trim()
        .chars()
        .filter(|c| c.is_ascii_alphabetic())
        .map(|c| c.to_ascii_uppercase())
        .collect();
    let name_part = match letters.len() {
        n if n >= 2 => letters[..2].to_string(),
        1 => format!("{}X", &letters[..1]),
        _ => "FD".to_string(),
    };

    let mem_str = format!("{:02}", max_members.max(0));
    let members_part = &mem_str[mem_str.len() - 2..];

    const ALPH: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
    let mut rng = rand::thread_rng();
    let rand_part: String = (0..4)
        .map(|_| ALPH[rng.gen_range(0..ALPH.len())] as char)
        .collect();
    format!("{name_part}{members_part}{rand_part}")
}

fn validate_family_setup(data: &FamilySetup) -> AppResult<()> {
    let len = data.name.trim().chars().count();
    if !(2..=40).contains(&len) {
        return Err(AppError::UnprocessableEntity(
            "Family name must be between 2 and 40 characters".to_string(),
        ));
    }
    if !(2..=20).contains(&data.max_members) {
        return Err(AppError::UnprocessableEntity(
            "max_members must be between 2 and 20".to_string(),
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

pub async fn setup_family(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(data): Json<FamilySetup>,
) -> AppResult<Json<Value>> {
    let user = require_admin(&state, &headers).await?;
    validate_family_setup(&data)?;

    let exists: i64 = match &state.db {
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
    if exists > 0 {
        return Err(AppError::bad_request("You already administer a family."));
    }

    let family_id = random_family_id();
    let plaintext = generate_family_secret_code(&data.name, data.max_members);
    let formatted = format!("{}-{}", &plaintext[..4], &plaintext[4..]);
    let hashed = hash_password(&plaintext).map_err(AppError::internal)?;
    let sha = hash_family_secret_code_lookup(&plaintext);
    // 5-minute ephemeral invite pass matching FamilyPage/ProfilePage countdown timer
    let expires_at = Utc::now() + Duration::minutes(5);
    let now = Utc::now();

    match &state.db {
        DbPool::Sqlite(p) => {
            sqlx::query(
                "INSERT INTO families (id, name, admin_id, secret_code_hash, secret_code_sha256, max_members, created_at, expires_at, storage_quota_bytes)
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, 524288000)",
            )
            .bind(&family_id)
            .bind(&data.name)
            .bind(user.id)
            .bind(&hashed)
            .bind(&sha)
            .bind(data.max_members)
            .bind(now)
            .bind(expires_at)
            .execute(p)
            .await?;
        }
        DbPool::Postgres(p) => {
            sqlx::query(
                "INSERT INTO families (id, name, admin_id, secret_code_hash, secret_code_sha256, max_members, created_at, expires_at, storage_quota_bytes)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8, 524288000)",
            )
            .bind(&family_id)
            .bind(&data.name)
            .bind(user.id as i32)
            .bind(&hashed)
            .bind(&sha)
            .bind(data.max_members as i32)
            .bind(now)
            .bind(expires_at)
            .execute(p)
            .await?;
        }
    }

    insert_family_member(&state.db, &family_id, user.id, "admin").await?;

    Ok(Json(json!({
        "family_id": family_id,
        "name": data.name,
        "secret_code": formatted,
        "max_members": data.max_members,
        "expires_at": expires_at,
    })))
}

type MemberRowTuple = (
    i64,
    String,
    i64,
    String,
    chrono::DateTime<Utc>,
    String,
    String,
);

pub async fn get_members(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> AppResult<Json<Value>> {
    let user = require_session(&state, &headers).await?;
    let Some(family_id) = user.family_id.as_deref() else {
        return Err(AppError::not_found("You do not belong to any family."));
    };

    let members: Vec<MemberRowTuple> = match &state.db {
        DbPool::Sqlite(p) => sqlx::query(
            "SELECT fm.id, fm.family_id, fm.user_id, fm.role, fm.joined_at, u.username, u.email
             FROM family_members fm JOIN users u ON u.id = fm.user_id WHERE fm.family_id = ?",
        )
        .bind(family_id)
        .fetch_all(p)
        .await?
        .into_iter()
        .map(|r| {
            (
                r.get("id"),
                r.get("family_id"),
                r.get("user_id"),
                r.get("role"),
                sq_dt(&r, "joined_at"),
                r.get("username"),
                r.get("email"),
            )
        })
        .collect(),
        DbPool::Postgres(p) => sqlx::query(
            "SELECT fm.id, fm.family_id, fm.user_id, fm.role, fm.joined_at, u.username, u.email
             FROM family_members fm JOIN users u ON u.id = fm.user_id WHERE fm.family_id = $1",
        )
        .bind(family_id)
        .fetch_all(p)
        .await?
        .into_iter()
        .map(|r| {
            (
                pg_i64(&r, "id"),
                r.get("family_id"),
                pg_i64(&r, "user_id"),
                r.get("role"),
                pg_dt(&r, "joined_at"),
                r.get("username"),
                r.get("email"),
            )
        })
        .collect(),
    };

    let accounts = list_storage_accounts(&state.db, family_id, true).await?;
    let fam_opt = get_family_by_id(&state.db, family_id).await?;
    let summary_map = if let Some(ref fam) = fam_opt {
        compute_family_storage_summary(&state.db, fam, &accounts)
            .await?
            .by_account
    } else {
        HashMap::new()
    };
    // (effective_cap, available, famdoc_used, raw_total, is_unlimited, acct_email)
    let mut storage_map: HashMap<i64, (i64, i64, i64, i64, bool, Option<String>)> = HashMap::new();
    for acct in accounts {
        let mut uid = acct.user_id;
        if uid.is_none() {
            if let Some(ref em) = acct.email {
                if let Some(m) = members.iter().find(|m| m.6.eq_ignore_ascii_case(em.trim())) {
                    uid = Some(m.2);
                    match &state.db {
                        DbPool::Sqlite(p) => {
                            let _ =
                                sqlx::query("UPDATE storage_accounts SET user_id = ? WHERE id = ?")
                                    .bind(m.2)
                                    .bind(acct.id)
                                    .execute(p)
                                    .await;
                        }
                        DbPool::Postgres(p) => {
                            let _ = sqlx::query(
                                "UPDATE storage_accounts SET user_id = $1 WHERE id = $2",
                            )
                            .bind(m.2 as i32)
                            .bind(acct.id as i32)
                            .execute(p)
                            .await;
                        }
                    }
                }
            }
        }
        if let Some(u) = uid {
            let entry = storage_map.entry(u).or_insert((0, 0, 0, 0, false, None));
            if let Some(bd) = summary_map.get(&acct.id) {
                entry.0 = entry
                    .0
                    .saturating_add(bd.effective_capacity_bytes.unwrap_or(0));
                entry.1 = entry.1.saturating_add(bd.available_bytes.unwrap_or(0));
                entry.2 = entry.2.saturating_add(bd.famdoc_used_bytes);
                entry.3 = entry.3.saturating_add(bd.raw_capacity_bytes.unwrap_or(0));
                if bd.raw_capacity_bytes.is_none() && acct.quota_checked_at.is_some() {
                    entry.4 = true;
                }
            }
            if acct.email.is_some() {
                entry.5 = acct.email;
            }
        }
    }

    let list: Vec<Value> = members
        .into_iter()
        .map(|(id, fid, uid, role, joined_at, username, email)| {
            let (connected, cap, avail, famdoc_used, raw_total, is_unlim, acct_email) =
                match storage_map.get(&uid) {
                    Some((c, av, fu, rt, unlim, em)) => {
                        (true, *c, *av, *fu, *rt, *unlim, em.clone())
                    }
                    None => (false, 0, 0, 0, 0, false, None),
                };
            json!({
                "id": id,
                "family_id": fid,
                "user_id": uid,
                "role": role,
                "joined_at": joined_at,
                "username": username,
                "email": email,
                "storage_contributed_bytes": cap,
                "storage_available_bytes": avail,
                "storage_famdoc_used_bytes": famdoc_used,
                "storage_raw_total_bytes": raw_total,
                "storage_is_unlimited": is_unlim,
                "storage_connected": connected,
                "storage_account_email": acct_email,
            })
        })
        .collect();

    Ok(Json(Value::Array(list)))
}

pub async fn remove_member(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(target_user_id): Path<i64>,
) -> AppResult<StatusCode> {
    let current = require_session(&state, &headers).await?;
    if current.role != "admin" {
        return Err(AppError::forbidden(
            "Only admins can remove family members.",
        ));
    }
    if current.id == target_user_id {
        return Err(AppError::bad_request(
            "Admins cannot remove themselves. Assign a new admin first.",
        ));
    }
    let Some(family_id) = current.family_id.as_deref() else {
        return Err(AppError::not_found("Member not found in your family."));
    };

    let member_exists: bool = match &state.db {
        DbPool::Sqlite(p) => {
            sqlx::query("SELECT 1 FROM family_members WHERE user_id = ? AND family_id = ?")
                .bind(target_user_id)
                .bind(family_id)
                .fetch_optional(p)
                .await?
                .is_some()
        }
        DbPool::Postgres(p) => {
            sqlx::query("SELECT 1 FROM family_members WHERE user_id = $1 AND family_id = $2")
                .bind(target_user_id as i32)
                .bind(family_id)
                .fetch_optional(p)
                .await?
                .is_some()
        }
    };
    if !member_exists {
        return Err(AppError::not_found("Member not found in your family."));
    }

    let target_user = get_user_by_id(&state.db, target_user_id).await?;
    let target_email = target_user.as_ref().map(|u| u.email.clone());

    // 1. Clean up or migrate storage accounts belonging to this member ONLY in this family
    cleanup_member_storage_accounts(
        &state,
        family_id,
        target_user_id,
        target_email.as_deref(),
    )
    .await?;

    // 2. Remove membership from THIS family only
    match &state.db {
        DbPool::Sqlite(p) => {
            sqlx::query("DELETE FROM family_members WHERE user_id = ? AND family_id = ?")
                .bind(target_user_id)
                .bind(family_id)
                .execute(p)
                .await?;
        }
        DbPool::Postgres(p) => {
            sqlx::query("DELETE FROM family_members WHERE user_id = $1 AND family_id = $2")
                .bind(target_user_id as i32)
                .bind(family_id)
                .execute(p)
                .await?;
        }
    }
    state.caches.invalidate_family(family_id);

    // 3. If the user still belongs to other families (or administers one), keep their account intact!
    let remaining_memberships = count_user_families(&state.db, target_user_id).await?;
    let remaining_admin_count: i64 = match &state.db {
        DbPool::Sqlite(p) => {
            sqlx::query_scalar("SELECT COUNT(*) FROM families WHERE admin_id = ?")
                .bind(target_user_id)
                .fetch_one(p)
                .await?
        }
        DbPool::Postgres(p) => {
            sqlx::query_scalar("SELECT CAST(COUNT(*) AS BIGINT) FROM families WHERE admin_id = $1")
                .bind(target_user_id as i32)
                .fetch_one(p)
                .await?
        }
    };

    if remaining_memberships > 0 || remaining_admin_count > 0 {
        let next_fam = list_user_families(&state.db, target_user_id)
            .await?
            .into_iter()
            .next()
            .map(|f| f.family_id);
        repoint_user_sessions_from_family(&state.db, target_user_id, family_id, next_fam.as_deref())
            .await?;
        return Ok(StatusCode::NO_CONTENT);
    }

    // 4. Last family removed: revoke ALL persistent sessions + legacy web/mobile JTIs
    let _ = revoke_all_user_sessions(&state.db, target_user_id).await;
    if let Some(ref tu) = target_user {
        for jti in [
            tu.current_token_jti.as_deref(),
            tu.mobile_token_jti.as_deref(),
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
    }

    // 5. Delete OTPs, preserve files/shared_links/audit_logs (NULL FK), delete user record
    match &state.db {
        DbPool::Sqlite(p) => {
            if let Some(ref em) = target_email {
                sqlx::query("DELETE FROM password_reset_otps WHERE email = ?")
                    .bind(em)
                    .execute(p)
                    .await?;
                sqlx::query("DELETE FROM family_join_otps WHERE LOWER(email) = LOWER(?)")
                    .bind(em)
                    .execute(p)
                    .await?;
            }
            sqlx::query("UPDATE files SET uploader_id = NULL WHERE uploader_id = ?")
                .bind(target_user_id)
                .execute(p)
                .await?;
            sqlx::query("UPDATE shared_links SET created_by = NULL WHERE created_by = ?")
                .bind(target_user_id)
                .execute(p)
                .await?;
            sqlx::query("UPDATE audit_logs SET user_id = NULL WHERE user_id = ?")
                .bind(target_user_id)
                .execute(p)
                .await?;
            sqlx::query("DELETE FROM users WHERE id = ?")
                .bind(target_user_id)
                .execute(p)
                .await?;
        }
        DbPool::Postgres(p) => {
            if let Some(ref em) = target_email {
                sqlx::query("DELETE FROM password_reset_otps WHERE email = $1")
                    .bind(em)
                    .execute(p)
                    .await?;
                sqlx::query("DELETE FROM family_join_otps WHERE LOWER(email) = LOWER($1)")
                    .bind(em)
                    .execute(p)
                    .await?;
            }
            sqlx::query("UPDATE files SET uploader_id = NULL WHERE uploader_id = $1")
                .bind(target_user_id as i32)
                .execute(p)
                .await?;
            sqlx::query("UPDATE shared_links SET created_by = NULL WHERE created_by = $1")
                .bind(target_user_id as i32)
                .execute(p)
                .await?;
            sqlx::query("UPDATE audit_logs SET user_id = NULL WHERE user_id = $1")
                .bind(target_user_id as i32)
                .execute(p)
                .await?;
            sqlx::query("DELETE FROM users WHERE id = $1")
                .bind(target_user_id as i32)
                .execute(p)
                .await?;
        }
    }

    Ok(StatusCode::NO_CONTENT)
}

async fn cleanup_member_storage_accounts(
    state: &AppState,
    family_id: &str,
    target_user_id: i64,
    target_email: Option<&str>,
) -> AppResult<()> {
    let accounts = list_storage_accounts(&state.db, family_id, false).await?;
    for sa in accounts {
        let is_owned = sa.user_id == Some(target_user_id)
            || (sa.email.is_some()
                && target_email.is_some()
                && sa
                    .email
                    .as_deref()
                    .zip(target_email)
                    .is_some_and(|(a, b)| a.eq_ignore_ascii_case(b)));
        if !is_owned {
            continue;
        }
        let file_count: i64 = match &state.db {
            DbPool::Sqlite(p) => {
                sqlx::query_scalar("SELECT COUNT(*) FROM files WHERE storage_account_id = ?")
                    .bind(sa.id)
                    .fetch_one(p)
                    .await?
            }
            DbPool::Postgres(p) => {
                sqlx::query_scalar(
                    "SELECT CAST(COUNT(*) AS BIGINT) FROM files WHERE storage_account_id = $1",
                )
                .bind(sa.id as i32)
                .fetch_one(p)
                .await?
            }
        };
        if file_count > 0 {
            state.storage.migrate_account_files(&state.db, sa.id).await;
            match &state.db {
                DbPool::Sqlite(p) => {
                    let _ = sqlx::query(
                        "UPDATE files SET storage_account_id = NULL WHERE storage_account_id = ?",
                    )
                    .bind(sa.id)
                    .execute(p)
                    .await;
                }
                DbPool::Postgres(p) => {
                    let _ = sqlx::query(
                        "UPDATE files SET storage_account_id = NULL WHERE storage_account_id = $1",
                    )
                    .bind(sa.id as i32)
                    .execute(p)
                    .await;
                }
            }
        }
        match &state.db {
            DbPool::Sqlite(p) => {
                let _ = sqlx::query("DELETE FROM storage_accounts WHERE id = ?")
                    .bind(sa.id)
                    .execute(p)
                    .await;
            }
            DbPool::Postgres(p) => {
                let _ = sqlx::query("DELETE FROM storage_accounts WHERE id = $1")
                    .bind(sa.id as i32)
                    .execute(p)
                    .await;
            }
        }
    }
    Ok(())
}

async fn repoint_user_sessions_from_family(
    pool: &DbPool,
    user_id: i64,
    removed_family_id: &str,
    next_family_id: Option<&str>,
) -> Result<(), sqlx::Error> {
    match pool {
        DbPool::Sqlite(p) => {
            sqlx::query(
                "UPDATE user_sessions SET active_family_id = ? WHERE user_id = ? AND active_family_id = ?",
            )
            .bind(next_family_id)
            .bind(user_id)
            .bind(removed_family_id)
            .execute(p)
            .await?;
        }
        DbPool::Postgres(p) => {
            sqlx::query(
                "UPDATE user_sessions SET active_family_id = $1 WHERE user_id = $2 AND active_family_id = $3",
            )
            .bind(next_family_id)
            .bind(user_id as i32)
            .bind(removed_family_id)
            .execute(p)
            .await?;
        }
    }
    Ok(())
}

fn extract_session_id(state: &AppState, headers: &HeaderMap) -> Option<String> {
    let tok = extract_bearer_token(headers)?;
    let claims =
        crate::crypto::decode_token(&tok, &state.config.jwt_secret, &state.config.jwt_algorithm)
            .ok()?;
    claims.sid
}

pub async fn list_families(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> AppResult<Json<Value>> {
    let user = require_session(&state, &headers).await?;
    let families = list_user_families(&state.db, user.id).await?;
    Ok(Json(json!({
        "active_family_id": user.family_id,
        "max_families": MAX_FAMILIES_PER_USER,
        "families": families,
    })))
}

pub async fn join_family_authenticated(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<FamilyJoinRequest>,
) -> AppResult<Json<Value>> {
    let mut user = require_session(&state, &headers).await?;
    let trimmed = body.secret_code.trim();
    let sc_len = trimmed.chars().count();
    if !(8..=12).contains(&sc_len) {
        return Err(AppError::UnprocessableEntity(
            "secret_code must be between 8 and 12 characters".to_string(),
        ));
    }

    let matched = find_family_by_secret_code_public(&state.db, trimmed)
        .await?
        .ok_or_else(|| {
            AppError::bad_request("Invalid secret code. Please check with your family admin.")
        })?;
    if let Some(exp) = matched.expires_at {
        if exp < Utc::now() {
            return Err(AppError::bad_request(
                "This family code has expired. Ask your admin to generate a new one.",
            ));
        }
    }

    let role = match insert_family_member_with_limits(
        &state.db,
        &matched.id,
        user.id,
        "member",
        matched.max_members,
    )
    .await?
    {
        InsertMemberOutcome::Inserted => {
            state.caches.invalidate_family(&matched.id);
            "member".to_string()
        }
        InsertMemberOutcome::AlreadyMember(r) => r,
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
    };

    if let Some(sid) = extract_session_id(&state, &headers) {
        let _ = set_session_active_family(&state.db, &sid, user.id, Some(&matched.id)).await;
    }
    user.family_id = Some(matched.id.clone());
    user.role = role.clone();

    let user_resp = build_user_response(&state.db, &user).await?;
    Ok(Json(json!({
        "family_id": matched.id,
        "name": matched.name,
        "role": role,
        "max_families": MAX_FAMILIES_PER_USER,
        "families": user_resp.families,
        "user": user_resp,
    })))
}

pub async fn switch_family(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<FamilySwitchRequest>,
) -> AppResult<Json<Value>> {
    let mut user = require_session(&state, &headers).await?;
    let target_fid = body.family_id.trim();
    if target_fid.is_empty() {
        return Err(AppError::bad_request("family_id is required."));
    }

    let role = get_user_membership_role(&state.db, target_fid, user.id)
        .await?
        .ok_or_else(|| AppError::forbidden("You do not belong to that family vault."))?;

    let Some(sid) = extract_session_id(&state, &headers) else {
        return Err(AppError::unauthorized(
            "Please sign in again to switch between family vaults.",
        ));
    };

    set_session_active_family(&state.db, &sid, user.id, Some(target_fid)).await?;
    user.family_id = Some(target_fid.to_string());
    user.role = role.clone();

    let user_resp = build_user_response(&state.db, &user).await?;
    Ok(Json(json!({
        "active_family_id": target_fid,
        "role": role,
        "max_families": MAX_FAMILIES_PER_USER,
        "families": user_resp.families,
        "user": user_resp,
    })))
}

pub async fn leave_family(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Option<Json<FamilyLeaveRequest>>,
) -> AppResult<Json<Value>> {
    let mut user = require_session(&state, &headers).await?;
    let target_fid = body
        .and_then(|Json(b)| b.family_id)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| user.family_id.clone())
        .ok_or_else(|| AppError::not_found("You do not belong to any family vault."))?;

    if get_user_membership_role(&state.db, &target_fid, user.id)
        .await?
        .is_none()
    {
        return Err(AppError::not_found(
            "You do not belong to that family vault.",
        ));
    }

    let fam = get_family_by_id(&state.db, &target_fid)
        .await?
        .ok_or_else(|| AppError::not_found("Family group not found."))?;

    if fam.admin_id == user.id {
        let member_cnt = family_member_count(&state.db, &target_fid).await?;
        if member_cnt > 1 {
            return Err(AppError::bad_request(
                "You are the owner of this family vault. Remove all other members before leaving.",
            ));
        }
        let (file_cnt, folder_cnt, storage_cnt, link_cnt): (i64, i64, i64, i64) = match &state.db {
            DbPool::Sqlite(p) => (
                sqlx::query_scalar("SELECT COUNT(*) FROM files WHERE family_id = ?")
                    .bind(&target_fid)
                    .fetch_one(p)
                    .await?,
                sqlx::query_scalar("SELECT COUNT(*) FROM folders WHERE family_id = ?")
                    .bind(&target_fid)
                    .fetch_one(p)
                    .await?,
                sqlx::query_scalar("SELECT COUNT(*) FROM storage_accounts WHERE family_id = ?")
                    .bind(&target_fid)
                    .fetch_one(p)
                    .await?,
                sqlx::query_scalar("SELECT COUNT(*) FROM shared_links WHERE family_id = ?")
                    .bind(&target_fid)
                    .fetch_one(p)
                    .await?,
            ),
            DbPool::Postgres(p) => (
                sqlx::query_scalar("SELECT CAST(COUNT(*) AS BIGINT) FROM files WHERE family_id = $1")
                    .bind(&target_fid)
                    .fetch_one(p)
                    .await?,
                sqlx::query_scalar(
                    "SELECT CAST(COUNT(*) AS BIGINT) FROM folders WHERE family_id = $1",
                )
                .bind(&target_fid)
                .fetch_one(p)
                .await?,
                sqlx::query_scalar(
                    "SELECT CAST(COUNT(*) AS BIGINT) FROM storage_accounts WHERE family_id = $1",
                )
                .bind(&target_fid)
                .fetch_one(p)
                .await?,
                sqlx::query_scalar(
                    "SELECT CAST(COUNT(*) AS BIGINT) FROM shared_links WHERE family_id = $1",
                )
                .bind(&target_fid)
                .fetch_one(p)
                .await?,
            ),
        };
        if file_cnt > 0 || folder_cnt > 0 || storage_cnt > 0 || link_cnt > 0 {
            return Err(AppError::bad_request(
                "This vault still contains files, folders, or connected storage accounts. Delete them before leaving.",
            ));
        }

        match &state.db {
            DbPool::Sqlite(p) => {
                let mut tx = p.begin().await?;
                sqlx::query("DELETE FROM audit_logs WHERE family_id = ?")
                    .bind(&target_fid)
                    .execute(&mut *tx)
                    .await?;
                sqlx::query("DELETE FROM family_members WHERE family_id = ?")
                    .bind(&target_fid)
                    .execute(&mut *tx)
                    .await?;
                sqlx::query("DELETE FROM families WHERE id = ?")
                    .bind(&target_fid)
                    .execute(&mut *tx)
                    .await?;
                tx.commit().await?;
            }
            DbPool::Postgres(p) => {
                let mut tx = p.begin().await?;
                sqlx::query("DELETE FROM audit_logs WHERE family_id = $1")
                    .bind(&target_fid)
                    .execute(&mut *tx)
                    .await?;
                sqlx::query("DELETE FROM family_members WHERE family_id = $1")
                    .bind(&target_fid)
                    .execute(&mut *tx)
                    .await?;
                sqlx::query("DELETE FROM families WHERE id = $1")
                    .bind(&target_fid)
                    .execute(&mut *tx)
                    .await?;
                tx.commit().await?;
            }
        }
    } else {
        cleanup_member_storage_accounts(&state, &target_fid, user.id, Some(&user.email)).await?;
        match &state.db {
            DbPool::Sqlite(p) => {
                sqlx::query("DELETE FROM family_members WHERE user_id = ? AND family_id = ?")
                    .bind(user.id)
                    .bind(&target_fid)
                    .execute(p)
                    .await?;
            }
            DbPool::Postgres(p) => {
                sqlx::query("DELETE FROM family_members WHERE user_id = $1 AND family_id = $2")
                    .bind(user.id as i32)
                    .bind(&target_fid)
                    .execute(p)
                    .await?;
            }
        }
    }

    state.caches.invalidate_family(&target_fid);

    let remaining = list_user_families(&state.db, user.id).await?;
    let next_fid = remaining.first().map(|f| f.family_id.clone());
    repoint_user_sessions_from_family(&state.db, user.id, &target_fid, next_fid.as_deref()).await?;

    if user.family_id.as_deref() == Some(target_fid.as_str()) {
        user.family_id = next_fid.clone();
        if let Some(ref nf) = next_fid {
            resolve_active_family_and_role(&state.db, &mut user, Some(nf)).await?;
        } else {
            user.role = "member".to_string();
        }
    }

    let user_resp = build_user_response(&state.db, &user).await?;
    Ok(Json(json!({
        "left_family_id": target_fid,
        "active_family_id": user_resp.family_id,
        "max_families": MAX_FAMILIES_PER_USER,
        "families": user_resp.families,
        "user": user_resp,
    })))
}

pub async fn get_details(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> AppResult<Json<Value>> {
    let user = require_session(&state, &headers).await?;
    let Some(family_id) = user.family_id.as_deref() else {
        return Err(AppError::not_found("You do not belong to any family."));
    };
    let fam = match &state.db {
        DbPool::Sqlite(p) => sqlx::query("SELECT * FROM families WHERE id = ?")
            .bind(family_id)
            .fetch_optional(p)
            .await?
            .as_ref()
            .map(map_family_sq),
        DbPool::Postgres(p) => sqlx::query("SELECT * FROM families WHERE id = $1")
            .bind(family_id)
            .fetch_optional(p)
            .await?
            .as_ref()
            .map(map_family_pg),
    }
    .ok_or_else(|| AppError::not_found("Family group not found."))?;

    Ok(Json(json!({
        "id": fam.id,
        "name": fam.name,
        "admin_id": fam.admin_id,
        "max_members": fam.max_members,
        "created_at": fam.created_at,
        "expires_at": fam.expires_at,
    })))
}

pub async fn update_details(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(data): Json<FamilySetup>,
) -> AppResult<Json<Value>> {
    let user = require_admin(&state, &headers).await?;
    validate_family_setup(&data)?;

    let active_fid = user
        .family_id
        .as_deref()
        .ok_or_else(|| AppError::not_found("You do not administer any family group."))?;

    let fam = match &state.db {
        DbPool::Sqlite(p) => sqlx::query("SELECT * FROM families WHERE id = ? AND admin_id = ?")
            .bind(active_fid)
            .bind(user.id)
            .fetch_optional(p)
            .await?
            .as_ref()
            .map(map_family_sq),
        DbPool::Postgres(p) => {
            sqlx::query("SELECT * FROM families WHERE id = $1 AND admin_id = $2")
                .bind(active_fid)
                .bind(user.id as i32)
                .fetch_optional(p)
                .await?
                .as_ref()
                .map(map_family_pg)
        }
    }
    .ok_or_else(|| AppError::not_found("You do not administer any family group."))?;

    let current_count = family_member_count(&state.db, &fam.id).await?;
    if data.max_members < current_count {
        return Err(AppError::bad_request(format!(
            "Cannot reduce capacity to {}. You already have {} active members.",
            data.max_members, current_count
        )));
    }

    let clean_name = data.name.trim();
    match &state.db {
        DbPool::Sqlite(p) => {
            sqlx::query("UPDATE families SET name = ?, max_members = ? WHERE id = ?")
                .bind(clean_name)
                .bind(data.max_members)
                .bind(&fam.id)
                .execute(p)
                .await?;
        }
        DbPool::Postgres(p) => {
            sqlx::query("UPDATE families SET name = $1, max_members = $2 WHERE id = $3")
                .bind(clean_name)
                .bind(data.max_members as i32)
                .bind(&fam.id)
                .execute(p)
                .await?;
        }
    }

    Ok(Json(json!({
        "id": fam.id,
        "name": clean_name,
        "admin_id": fam.admin_id,
        "max_members": data.max_members,
        "created_at": fam.created_at,
        "expires_at": fam.expires_at,
    })))
}

pub async fn regenerate_code(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(data): Json<FamilySetup>,
) -> AppResult<Json<Value>> {
    let user = require_admin(&state, &headers).await?;
    validate_family_setup(&data)?;

    let active_fid = user
        .family_id
        .as_deref()
        .ok_or_else(|| AppError::not_found("You do not administer any family group."))?;

    let fam = match &state.db {
        DbPool::Sqlite(p) => sqlx::query("SELECT * FROM families WHERE id = ? AND admin_id = ?")
            .bind(active_fid)
            .bind(user.id)
            .fetch_optional(p)
            .await?
            .as_ref()
            .map(map_family_sq),
        DbPool::Postgres(p) => {
            sqlx::query("SELECT * FROM families WHERE id = $1 AND admin_id = $2")
                .bind(active_fid)
                .bind(user.id as i32)
                .fetch_optional(p)
                .await?
                .as_ref()
                .map(map_family_pg)
        }
    }
    .ok_or_else(|| AppError::not_found("You do not administer any family group."))?;

    let eff_name = if data.name.trim().is_empty() {
        fam.name.clone()
    } else {
        data.name.trim().to_string()
    };
    let eff_max = data.max_members;

    let plaintext = generate_family_secret_code(&eff_name, eff_max);
    let formatted = format!("{}-{}", &plaintext[..4], &plaintext[4..]);
    let hashed = hash_password(&plaintext).map_err(AppError::internal)?;
    let sha = hash_family_secret_code_lookup(&plaintext);
    // 5-minute ephemeral invite pass matching FamilyPage/ProfilePage countdown timer
    let expires_at = Utc::now() + Duration::minutes(5);

    match &state.db {
        DbPool::Sqlite(p) => {
            sqlx::query(
                "UPDATE families SET name = ?, max_members = ?, secret_code_hash = ?, secret_code_sha256 = ?, expires_at = ? WHERE id = ?",
            )
            .bind(&eff_name)
            .bind(eff_max)
            .bind(&hashed)
            .bind(&sha)
            .bind(expires_at)
            .bind(&fam.id)
            .execute(p)
            .await?;
        }
        DbPool::Postgres(p) => {
            sqlx::query(
                "UPDATE families SET name = $1, max_members = $2, secret_code_hash = $3, secret_code_sha256 = $4, expires_at = $5 WHERE id = $6",
            )
            .bind(&eff_name)
            .bind(eff_max as i32)
            .bind(&hashed)
            .bind(&sha)
            .bind(expires_at)
            .bind(&fam.id)
            .execute(p)
            .await?;
        }
    }

    Ok(Json(json!({
        "family_id": fam.id,
        "name": eff_name,
        "secret_code": formatted,
        "max_members": eff_max,
        "expires_at": expires_at,
    })))
}

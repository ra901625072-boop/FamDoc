# FamDoc Rust Backend (`backend-rs/`) — Cutover & Rollback Runbook

## 1. Zero-Downtime Compatibility Guarantee
- **Same 10 database tables** (`users`, `families`, `family_members`, `folders`, `files`, `storage_accounts`, `audit_logs`, `shared_links`, `revoked_tokens`, `password_reset_otps`) and idempotent `CREATE TABLE IF NOT EXISTS` / `BIGINT` DDL.
- **Zero re-encryption:** Byte-for-byte compatible Fernet (`STORAGE_CONFIG_ENCRYPTION_KEY` raw 32-byte urlsafe-b64 or SHA-256 derived, or `JWT_SECRET` SHA-256 fallback, plus plaintext JSON legacy fallback).
- **Zero forced logouts:** Same `HS256` JWT claims (`sub`, `id`/`user_id`, `role`, `client_type`, `scope`, `file_id`, `jti`, `exp`), `revoked_tokens` table, and web (`current_token_jti`) vs mobile (`mobile_token_jti`) split.
- **HA Parity:** Implements `ha_sync_state`, `ha_change_log`, `ha_conflicts`, `ha_log_change()` trigger, odd/even strided sequences, advisory lock `7321274638790721`, passive cold-start-safe failover, incremental replay, SHA-256 checksum audit, and `503` + `Retry-After: 5` write-drain gate.

---

## 2. Pre-Cutover Checklist (Do Before Swapping Railway)
1. **Verify required env vars on Railway** (never commit secrets):
   - `APP_ENV=production`
   - `JWT_SECRET` (must NOT equal default secret — server aborts startup otherwise)
   - `STORAGE_CONFIG_ENCRYPTION_KEY` (must match existing production Fernet key)
   - `DATABASE_URL` (pooled Neon URL) and `DATABASE_URL_UNPOOLED` (direct Neon URL for DDL)
   - `INTERNAL_API_SECRET` (now **required** on ALL 4 `/api/internal/*` routes including `/api/internal/cleanup-retention`)
   - `BACKEND_URL`, `FRONTEND_URL`, `SERVE_FRONTEND=false`, `PORT` (injected by Railway)
   - Optional: `HA_ENABLED=true`, `BACKUP_DATABASE_URL`, `BACKUP_DATABASE_URL_UNPOOLED`, `GOOGLE_CLIENT_ID`, `GOOGLE_CLIENT_SECRET`, `R2_*`, `RESEND_API_KEY`, `SMTP_*`, `VIRUSTOTAL_API_KEY`, `REDIS_URL`, `LOCAL_VAULT_DIR`.
2. **Client drift fixes (apply only after approval):**
   - `frontend/src/api/client.ts:537-538`: change `q`→`query`, `category`→`file_type`.
   - `frontend/src/services/uploadManager.ts:163`: change `content_type`→`file_type` (fixes direct >50 MB R2 uploads).
   - `frontend/src/api/client.ts:263`: align `verifyResetOTP` return type (`{ message: string }`).
   - `android/.../data/api/SearchApi.kt`: change `q`→`query`, `type`→`file_type`, `uploader`→`uploader_id`.
3. **Behavioral changes intentionally hardened in `backend-rs/`:**
   - `mock_google_*` tokens rejected (`401`) unless `APP_ENV=development`.
   - `/api/internal/cleanup-retention` fails closed (`403`) when `INTERNAL_API_SECRET` is unset/invalid.
   - Plaintext OTP no longer logged at `INFO` after Resend/SMTP delivery succeeds.
   - Family invite code `expires_at` preserves the intentional **1-minute** ephemeral limit across `auth.rs` and `family.rs` (matching commit `7027819` and the live countdown UI in `FamilyPage.tsx` / `ProfilePage.tsx`).
   - `backend-rs/Dockerfile` builds from the repository root (`docker build -f backend-rs/Dockerfile .`) with `FROM rust:1-slim-bookworm AS builder` (satisfying the Rust `1.89+` MSRV of `Cargo.lock`).
   - Password reset explicitly inserts both `current_token_jti` and `mobile_token_jti` into `revoked_tokens`.
   - `preview_token` minted per caller outside shared family caches (no cross-user token leak).
   - `oauth/url` keeps `client_secret` encrypted in DB, never in URL `state` JWT.
   - `.svg` served with `Content-Disposition: attachment` + `Content-Security-Policy: sandbox` + `X-Content-Type-Options: nosniff`.
   - Local vault rejects path traversal (`..`, `/`, `\`, null bytes).
   - Redis rate limiter checks `>= max_requests` before `ZADD`.
   - `folders` cache checked before SQL aggregation; `dashboard` category breakdown runs in SQL.

---

## 3. Canary Cutover Steps (Railway)
1. **Deploy canary service** pointing at `backend-rs/Dockerfile` against a **branch/staging Neon DB first**.
   - Verify container starts cleanly in <1s and binds `0.0.0.0:$PORT`.
   - Verify `GET /api/health` returns `200 {"status":"ok","db_mode":"single_primary"}` (or `"primary_neon"` if HA enabled).
2. **Smoke tests on canary:**
   - Existing admin login (verifies `$2b$` bcrypt + existing JWT compatibility).
   - Existing Google Drive connected account read/preview (verifies existing Fernet decryption).
   - Upload PDF + image thumbnail + MP4 Range `206` preview.
   - Share link creation, password download, revocation.
   - `POST /api/internal/cleanup-retention` returns `403` without secret, `200` with secret.
3. **Promote to primary:**
   - Update `railway.json`:
     - `build.dockerfilePath`: `"backend-rs/Dockerfile"`
     - `deploy.startCommand`: `"famdoc-backend"` (or omit to use Docker `CMD`)
   - Update `.github/workflows/ci.yml` to add a Rust job (`cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`).
   - Keep `backend/` intact for at least one release cycle as rollback oracle.

---

## 4. Rollback Plan (< 1 Minute)
1. In `railway.json` (or Railway dashboard service settings), revert:
   - `build.dockerfilePath`: `"Dockerfile"`
   - `deploy.startCommand`: `"uvicorn main:app --host 0.0.0.0 --port ${PORT:-8000}"`
2. Trigger redeploy (or roll back to previous Railway deployment).
3. **No DB migration rollback, no password resets, no re-encryption, and no forced logouts are required.**

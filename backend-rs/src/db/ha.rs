//! FamDoc High Availability (HA) Database Coordinator — full Rust port of `backend/db_ha.py`.
//!
//! Features:
//! - Primary (Neon) + Backup/Failover (Supabase) PostgreSQL routing
//! - Cold-start-safe passive circuit breaker (tolerates Neon 5-min scale-to-zero)
//! - PG 15+ trigger-based CDC outbox (`public.ha_change_log`) + `ha_conflicts` + `ha_sync_state`
//! - Strided odd (neon) / even (supabase) sequences preventing PK collisions
//! - Advisory lock `7321274638790721` coordinating backup/failback
//! - Incremental replay + SHA-256 parity audit + full snapshot repair
//! - Write-drain gate returning `503 Service Unavailable` + `Retry-After: 5` during `FAILBACK_SYNCING`

use crate::db::DbPool;
use chrono::{DateTime, Utc};
use parking_lot::{Condvar, Mutex};
use serde::Serialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use sqlx::{PgPool, Row};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const HA_ADVISORY_LOCK_ID: i64 = 7_321_274_638_790_721;

pub const TABLE_ORDER: &[(&str, &str)] = &[
    ("users", "id"),
    ("families", "id"),
    ("family_members", "id"),
    ("storage_accounts", "id"),
    ("folders", "id"),
    ("files", "id"),
    ("audit_logs", "id"),
    ("shared_links", "id"),
    ("revoked_tokens", "jti"),
    ("user_sessions", "session_id"),
    ("password_reset_otps", "id"),
    ("family_join_otps", "id"),
];

pub const INT_SEQUENCE_TABLES: &[(&str, &str, &str)] = &[
    ("users", "id", "users_id_seq"),
    ("family_members", "id", "family_members_id_seq"),
    ("folders", "id", "folders_id_seq"),
    ("files", "id", "files_id_seq"),
    ("storage_accounts", "id", "storage_accounts_id_seq"),
    ("audit_logs", "id", "audit_logs_id_seq"),
    ("password_reset_otps", "id", "password_reset_otps_id_seq"),
    ("family_join_otps", "id", "family_join_otps_id_seq"),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum HaMode {
    SinglePrimary,
    PrimaryNeon,
    FailoverSupabase,
    FailbackSyncing,
    ConflictHold,
}

impl HaMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::SinglePrimary => "single_primary",
            Self::PrimaryNeon => "primary_neon",
            Self::FailoverSupabase => "failover_supabase",
            Self::FailbackSyncing => "failback_syncing",
            Self::ConflictHold => "conflict_hold",
        }
    }
}

pub struct FailbackDrainError;

struct HaInner {
    mode: HaMode,
    active_writes: usize,
    consecutive_primary_failures: u32,
    consecutive_primary_successes: u32,
    last_failover_at: Option<DateTime<Utc>>,
    last_failback_at: Option<DateTime<Utc>>,
    last_backup_at: Option<DateTime<Utc>>,
    last_backup_status: String,
    last_backup_error: Option<String>,
    last_checksum_at: Option<DateTime<Utc>>,
    last_checksum_ok: Option<bool>,
    backup_degraded: bool,
    conflict_error: Option<String>,
}

#[derive(Clone)]
pub struct DbHaCoordinator {
    pub primary_pool: Option<PgPool>,
    pub primary_mig_pool: Option<PgPool>,
    pub backup_pool: Option<PgPool>,
    pub backup_mig_pool: Option<PgPool>,
    pub ha_enabled: bool,
    pub failover_threshold: u32,
    pub failback_threshold: u32,
    pub recovery_probe_seconds: u64,
    pub backup_interval_minutes: u64,
    pub checksum_interval_hours: u64,
    inner: Arc<(Mutex<HaInner>, Condvar)>,
    stop_flag: Arc<AtomicBool>,
}

pub struct WriteGuard {
    inner: Arc<(Mutex<HaInner>, Condvar)>,
}

impl Drop for WriteGuard {
    fn drop(&mut self) {
        let (lock, cond) = &*self.inner;
        let mut g = lock.lock();
        g.active_writes = g.active_writes.saturating_sub(1);
        if g.active_writes == 0 {
            cond.notify_all();
        }
    }
}

impl DbHaCoordinator {
    pub fn single_primary() -> Self {
        Self::new(None, None, None, None, false, 3, 3, 30, 30, 24)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn new(
        primary_pool: Option<PgPool>,
        primary_mig_pool: Option<PgPool>,
        backup_pool: Option<PgPool>,
        backup_mig_pool: Option<PgPool>,
        ha_enabled: bool,
        failover_threshold: u32,
        failback_threshold: u32,
        recovery_probe_seconds: u64,
        backup_interval_minutes: u64,
        checksum_interval_hours: u64,
    ) -> Self {
        let enabled = ha_enabled && backup_pool.is_some() && backup_mig_pool.is_some();
        let initial_mode = if enabled {
            HaMode::PrimaryNeon
        } else {
            HaMode::SinglePrimary
        };
        Self {
            primary_pool,
            primary_mig_pool,
            backup_pool,
            backup_mig_pool,
            ha_enabled: enabled,
            failover_threshold: failover_threshold.max(1),
            failback_threshold: failback_threshold.max(1),
            recovery_probe_seconds: recovery_probe_seconds.max(5),
            backup_interval_minutes: backup_interval_minutes.max(1),
            checksum_interval_hours: checksum_interval_hours.max(1),
            inner: Arc::new((
                Mutex::new(HaInner {
                    mode: initial_mode,
                    active_writes: 0,
                    consecutive_primary_failures: 0,
                    consecutive_primary_successes: 0,
                    last_failover_at: None,
                    last_failback_at: None,
                    last_backup_at: None,
                    last_backup_status: "never".to_string(),
                    last_backup_error: None,
                    last_checksum_at: None,
                    last_checksum_ok: None,
                    backup_degraded: false,
                    conflict_error: None,
                }),
                Condvar::new(),
            )),
            stop_flag: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn mode(&self) -> HaMode {
        self.inner.0.lock().mode
    }

    pub fn set_mode_for_test(&self, mode: HaMode) {
        self.inner.0.lock().mode = mode;
    }

    pub fn active_pool(&self, fallback: &DbPool) -> DbPool {
        if self.ha_enabled {
            let m = self.mode();
            if matches!(m, HaMode::FailoverSupabase | HaMode::ConflictHold) {
                if let Some(ref bp) = self.backup_pool {
                    return DbPool::Postgres(bp.clone());
                }
            } else if let Some(ref pp) = self.primary_pool {
                return DbPool::Postgres(pp.clone());
            }
        }
        fallback.clone()
    }

    pub fn status_snapshot(&self) -> Value {
        let g = self.inner.0.lock();
        json!({
            "ha_enabled": self.ha_enabled,
            "mode": g.mode.as_str(),
            "backup_configured": self.backup_pool.is_some(),
            "backup_degraded": g.backup_degraded,
            "consecutive_primary_failures": g.consecutive_primary_failures,
            "consecutive_primary_successes": g.consecutive_primary_successes,
            "last_failover_at": g.last_failover_at.map(|d| d.to_rfc3339()),
            "last_failback_at": g.last_failback_at.map(|d| d.to_rfc3339()),
            "last_backup_at": g.last_backup_at.map(|d| d.to_rfc3339()),
            "last_backup_status": g.last_backup_status,
            "last_backup_error": g.last_backup_error,
            "last_checksum_at": g.last_checksum_at.map(|d| d.to_rfc3339()),
            "last_checksum_ok": g.last_checksum_ok,
            "conflict_error": g.conflict_error,
        })
    }

    pub fn track_write(&self) -> Result<WriteGuard, FailbackDrainError> {
        let mut g = self.inner.0.lock();
        if g.mode == HaMode::FailbackSyncing {
            return Err(FailbackDrainError);
        }
        g.active_writes += 1;
        Ok(WriteGuard {
            inner: self.inner.clone(),
        })
    }

    pub fn wait_for_active_writes(&self, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        let (lock, cond) = &*self.inner;
        let mut g = lock.lock();
        while g.active_writes > 0 {
            let now = Instant::now();
            if now >= deadline {
                return false;
            }
            cond.wait_for(&mut g, deadline - now);
        }
        true
    }

    pub async fn ping_pg(pool: &PgPool) -> bool {
        sqlx::query("SELECT 1").execute(pool).await.is_ok()
    }

    pub async fn select_boot_mode(&self) -> HaMode {
        if !self.ha_enabled {
            self.inner.0.lock().mode = HaMode::SinglePrimary;
            return HaMode::SinglePrimary;
        }
        if let Some(ref p) = self.primary_mig_pool {
            if Self::ping_pg(p).await {
                let mut g = self.inner.0.lock();
                g.mode = HaMode::PrimaryNeon;
                g.consecutive_primary_failures = 0;
                return HaMode::PrimaryNeon;
            }
        }
        if let Some(ref b) = self.backup_mig_pool {
            if Self::ping_pg(b).await {
                tracing::error!(
                    "HA BOOT: Neon unreachable at startup; booting directly into FAILOVER_SUPABASE"
                );
                let mut g = self.inner.0.lock();
                g.mode = HaMode::FailoverSupabase;
                g.last_failover_at = Some(Utc::now());
                g.consecutive_primary_successes = 0;
                return HaMode::FailoverSupabase;
            }
        }
        tracing::error!("HA BOOT: Both Neon and Supabase unreachable; defaulting to PRIMARY_NEON");
        self.inner.0.lock().mode = HaMode::PrimaryNeon;
        HaMode::PrimaryNeon
    }

    /// Passive cold-start-safe failover: tolerates transient Neon wakeups before tripping.
    pub async fn report_primary_error(&self, err_msg: &str) -> bool {
        if !self.ha_enabled || !is_connectivity_error(err_msg) {
            return false;
        }
        let mut count = {
            let mut g = self.inner.0.lock();
            if g.mode != HaMode::PrimaryNeon {
                return false;
            }
            g.consecutive_primary_failures += 1;
            g.consecutive_primary_failures
        };

        while count < self.failover_threshold {
            tokio::time::sleep(Duration::from_secs_f64((0.5 * count as f64).min(3.0))).await;
            if let Some(ref p) = self.primary_pool {
                if Self::ping_pg(p).await {
                    self.inner.0.lock().consecutive_primary_failures = 0;
                    return false;
                }
            }
            count = {
                let mut g = self.inner.0.lock();
                g.consecutive_primary_failures += 1;
                g.consecutive_primary_failures
            };
        }

        let backup_alive = match self.backup_pool {
            Some(ref b) => Self::ping_pg(b).await,
            None => false,
        };
        if !backup_alive {
            tracing::error!("HA: Neon exceeded threshold, but Supabase backup unreachable too");
            return false;
        }

        let mut g = self.inner.0.lock();
        if g.mode == HaMode::PrimaryNeon {
            g.mode = HaMode::FailoverSupabase;
            g.last_failover_at = Some(Utc::now());
            g.consecutive_primary_successes = 0;
            tracing::error!(
                "HA FAILOVER: Switched active DB to FAILOVER_SUPABASE after {count} consecutive failures"
            );
            return true;
        }
        false
    }

    pub fn report_primary_success(&self) {
        if !self.ha_enabled {
            return;
        }
        let mut g = self.inner.0.lock();
        if g.mode == HaMode::PrimaryNeon && g.consecutive_primary_failures > 0 {
            g.consecutive_primary_failures = 0;
        }
    }

    pub async fn run_backup_cycle(&self, force_checksum: bool) -> Value {
        if !self.ha_enabled {
            return json!({ "skipped": true, "reason": "ha_disabled" });
        }
        let (Some(p_mig), Some(b_mig)) = (&self.primary_mig_pool, &self.backup_mig_pool) else {
            return json!({ "skipped": true, "reason": "ha_disabled" });
        };
        let mode = self.mode();
        if mode != HaMode::PrimaryNeon {
            return json!({ "skipped": true, "reason": format!("mode={}", mode.as_str()) });
        }
        if !Self::ping_pg(b_mig).await {
            let mut g = self.inner.0.lock();
            g.backup_degraded = true;
            g.last_backup_status = "degraded".to_string();
            g.last_backup_error = Some("Supabase backup unreachable".to_string());
            return json!({ "skipped": true, "reason": "backup_unreachable" });
        }

        let b_seq: i64 = sqlx::query_scalar(
            "SELECT COALESCE(last_replicated_seq, 0) FROM public.ha_sync_state WHERE id = 1",
        )
        .fetch_optional(b_mig)
        .await
        .ok()
        .flatten()
        .unwrap_or(0);
        let b_users: i64 = sqlx::query_scalar("SELECT CAST(COUNT(*) AS BIGINT) FROM public.users")
            .fetch_one(b_mig)
            .await
            .unwrap_or(0);
        let p_users: i64 = sqlx::query_scalar("SELECT CAST(COUNT(*) AS BIGINT) FROM public.users")
            .fetch_one(p_mig)
            .await
            .unwrap_or(0);

        let mut res = if b_seq == 0 && b_users == 0 && p_users > 0 {
            match sync_full_snapshot(p_mig, b_mig, "neon", "supabase").await {
                Ok(counts) => json!({ "mode": "full_snapshot", "counts": counts }),
                Err(e) => return self.record_backup_error(&e),
            }
        } else {
            let r = replay_change_log(p_mig, b_mig, "neon", "supabase", 5000, None).await;
            if r["conflict"].as_bool().unwrap_or(false) {
                return self.record_backup_error(r["error"].as_str().unwrap_or("Backup conflict"));
            }
            if let Some(err) = r["error"].as_str() {
                return self.record_backup_error(err);
            }
            r
        };

        let should_checksum = force_checksum || {
            let g = self.inner.0.lock();
            match g.last_checksum_at {
                None => true,
                Some(dt) => {
                    (Utc::now() - dt).num_seconds() >= (self.checksum_interval_hours * 3600) as i64
                }
            }
        };

        if should_checksum {
            if let (Ok(ps), Ok(bs)) = (
                compute_table_checksums(p_mig).await,
                compute_table_checksums(b_mig).await,
            ) {
                let mut ok = ps == bs;
                if !ok {
                    tracing::warn!(
                        "HA checksum drift detected Neon vs Supabase; repairing via full snapshot"
                    );
                    if sync_full_snapshot(p_mig, b_mig, "neon", "supabase")
                        .await
                        .is_ok()
                    {
                        if let Ok(bs_after) = compute_table_checksums(b_mig).await {
                            ok = ps == bs_after;
                        }
                    }
                }
                let mut g = self.inner.0.lock();
                g.last_checksum_at = Some(Utc::now());
                g.last_checksum_ok = Some(ok);
                if let Some(obj) = res.as_object_mut() {
                    obj.insert("checksum_ok".to_string(), json!(ok));
                }
            }
        }

        let _ = prune_replicated_change_log(p_mig, b_mig, "neon", 7).await;

        let mut g = self.inner.0.lock();
        g.backup_degraded = false;
        g.last_backup_at = Some(Utc::now());
        g.last_backup_status = "ok".to_string();
        g.last_backup_error = None;
        res
    }

    fn record_backup_error(&self, msg: &str) -> Value {
        let mut g = self.inner.0.lock();
        g.backup_degraded = true;
        g.last_backup_status = "error".to_string();
        g.last_backup_error = Some(msg.to_string());
        tracing::error!("HA backup cycle failed: {msg}");
        json!({ "skipped": false, "error": msg })
    }

    pub async fn attempt_failback(&self) -> Value {
        if !self.ha_enabled {
            return json!({ "ok": false, "reason": "ha_disabled" });
        }
        let (Some(p_mig), Some(b_mig)) = (&self.primary_mig_pool, &self.backup_mig_pool) else {
            return json!({ "ok": false, "reason": "ha_disabled" });
        };

        let prev_mode = {
            let mut g = self.inner.0.lock();
            if !matches!(g.mode, HaMode::FailoverSupabase | HaMode::ConflictHold) {
                return json!({ "ok": false, "reason": format!("mode={}", g.mode.as_str()) });
            }
            let prev = g.mode;
            g.mode = HaMode::FailbackSyncing;
            prev
        };

        if !self.wait_for_active_writes(Duration::from_secs(10)) {
            self.inner.0.lock().mode = prev_mode;
            return json!({ "ok": false, "reason": "active_writes_drain_timeout" });
        }

        let mut lock_conn = match p_mig.acquire().await {
            Ok(c) => c,
            Err(e) => {
                self.inner.0.lock().mode = prev_mode;
                return json!({ "ok": false, "error": e.to_string() });
            }
        };

        let acquired: bool = sqlx::query_scalar("SELECT pg_try_advisory_lock($1)")
            .bind(HA_ADVISORY_LOCK_ID)
            .fetch_one(&mut *lock_conn)
            .await
            .unwrap_or(false);
        if !acquired {
            self.inner.0.lock().mode = prev_mode;
            return json!({ "ok": false, "reason": "advisory_lock_busy" });
        }

        let mut total_applied = 0i64;
        loop {
            let r = replay_change_log(b_mig, p_mig, "supabase", "neon", 5000, Some(b_mig)).await;
            if r["conflict"].as_bool().unwrap_or(false) {
                let err = r["error"].as_str().unwrap_or("conflict").to_string();
                let _ = sqlx::query("SELECT pg_advisory_unlock($1)")
                    .bind(HA_ADVISORY_LOCK_ID)
                    .execute(&mut *lock_conn)
                    .await;
                let mut g = self.inner.0.lock();
                g.mode = HaMode::ConflictHold;
                g.conflict_error = Some(err.clone());
                return json!({ "ok": false, "conflict": true, "error": err });
            }
            if let Some(err) = r["error"].as_str() {
                let _ = sqlx::query("SELECT pg_advisory_unlock($1)")
                    .bind(HA_ADVISORY_LOCK_ID)
                    .execute(&mut *lock_conn)
                    .await;
                self.inner.0.lock().mode = HaMode::FailoverSupabase;
                return json!({ "ok": false, "error": err });
            }
            let applied = r["applied"].as_i64().unwrap_or(0);
            total_applied += applied;
            if applied < 5000 {
                break;
            }
        }

        let _ = sqlx::query("SELECT pg_advisory_unlock($1)")
            .bind(HA_ADVISORY_LOCK_ID)
            .execute(&mut *lock_conn)
            .await;

        {
            let mut g = self.inner.0.lock();
            g.mode = HaMode::PrimaryNeon;
            g.consecutive_primary_failures = 0;
            g.consecutive_primary_successes = 0;
            g.conflict_error = None;
            g.last_failback_at = Some(Utc::now());
        }

        let post = self.run_backup_cycle(true).await;
        json!({ "ok": true, "replayed": total_applied, "post_failback_backup": post })
    }

    pub fn start_background_workers(&self) {
        if !self.ha_enabled {
            return;
        }
        let ha_probe = self.clone();
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_secs(ha_probe.recovery_probe_seconds)).await;
                if ha_probe.stop_flag.load(Ordering::Relaxed) {
                    break;
                }
                if ha_probe.mode() != HaMode::FailoverSupabase {
                    continue;
                }
                if let Some(ref p) = ha_probe.primary_mig_pool {
                    if Self::ping_pg(p).await {
                        let succ = {
                            let mut g = ha_probe.inner.0.lock();
                            g.consecutive_primary_successes += 1;
                            g.consecutive_primary_successes
                        };
                        tracing::info!(
                            "HA recovery probe: Neon healthy ({succ}/{})",
                            ha_probe.failback_threshold
                        );
                        if succ >= ha_probe.failback_threshold {
                            let _ = ha_probe.attempt_failback().await;
                        }
                    } else {
                        ha_probe.inner.0.lock().consecutive_primary_successes = 0;
                    }
                }
            }
        });

        let ha_bak = self.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs(20)).await;
            while !ha_bak.stop_flag.load(Ordering::Relaxed) {
                if ha_bak.mode() == HaMode::PrimaryNeon {
                    let _ = ha_bak.run_backup_cycle(false).await;
                }
                tokio::time::sleep(Duration::from_secs(ha_bak.backup_interval_minutes * 60)).await;
            }
        });
    }

    pub fn stop_background_workers(&self) {
        self.stop_flag.store(true, Ordering::Relaxed);
    }
}

pub fn is_connectivity_error(msg: &str) -> bool {
    let lower = msg.to_ascii_lowercase();
    let non_outage = [
        "lock timeout",
        "deadlock detected",
        "permission denied",
        "syntax error",
        "does not exist",
        "unique constraint",
        "foreign key",
    ];
    if non_outage.iter().any(|m| lower.contains(m)) {
        return false;
    }
    [
        "connection",
        "timed out",
        "timeout",
        "refused",
        "reset by peer",
        "broken pipe",
        "closed",
        "unreachable",
        "eof",
    ]
    .iter()
    .any(|m| lower.contains(m))
}

pub async fn install_ha_schema(pool: &PgPool, role: &str) -> Result<(), sqlx::Error> {
    if !matches!(role, "neon" | "supabase") {
        return Err(sqlx::Error::Protocol(format!(
            "Unsupported HA role: {role}"
        )));
    }

    let mut tx = pool.begin().await?;
    sqlx::query("SET LOCAL lock_timeout = '5s'")
        .execute(&mut *tx)
        .await?;

    let ddl = [
        "CREATE TABLE IF NOT EXISTS public.ha_sync_state (
            id INTEGER PRIMARY KEY CHECK (id = 1),
            db_role VARCHAR(16) NOT NULL,
            epoch BIGINT NOT NULL DEFAULT 1,
            last_replicated_seq BIGINT NOT NULL DEFAULT 0,
            last_backup_at TIMESTAMPTZ,
            last_checksum_at TIMESTAMPTZ,
            last_checksum_ok BOOLEAN,
            status VARCHAR(32) NOT NULL DEFAULT 'ok',
            details TEXT
        )",
        "CREATE TABLE IF NOT EXISTS public.ha_change_log (
            seq BIGSERIAL PRIMARY KEY,
            origin_db VARCHAR(16) NOT NULL,
            epoch BIGINT NOT NULL DEFAULT 1,
            table_name VARCHAR(64) NOT NULL,
            op CHAR(1) NOT NULL CHECK (op IN ('I', 'U', 'D')),
            pk_json JSONB NOT NULL,
            row_json JSONB,
            created_at TIMESTAMPTZ NOT NULL DEFAULT now()
        )",
        "CREATE INDEX IF NOT EXISTS ix_ha_change_log_origin_seq ON public.ha_change_log (origin_db, seq)",
        "CREATE INDEX IF NOT EXISTS ix_ha_change_log_created_at ON public.ha_change_log (created_at)",
        "CREATE TABLE IF NOT EXISTS public.ha_conflicts (
            id BIGSERIAL PRIMARY KEY,
            detected_at TIMESTAMPTZ NOT NULL DEFAULT now(),
            source_db VARCHAR(16) NOT NULL,
            target_db VARCHAR(16) NOT NULL,
            table_name VARCHAR(64) NOT NULL,
            op CHAR(1) NOT NULL,
            pk_json JSONB NOT NULL,
            row_json JSONB,
            error_message TEXT NOT NULL,
            resolved BOOLEAN NOT NULL DEFAULT FALSE
        )",
        "CREATE OR REPLACE FUNCTION public.ha_log_change()
        RETURNS TRIGGER AS $$
        DECLARE
            v_pk_col TEXT := TG_ARGV[0];
            v_role   TEXT;
            v_epoch  BIGINT;
            v_row    JSONB;
            v_pk_val JSONB;
        BEGIN
            IF current_setting('ha.replaying', true) = 'on' THEN
                RETURN COALESCE(NEW, OLD);
            END IF;
            SELECT db_role, epoch INTO v_role, v_epoch FROM public.ha_sync_state WHERE id = 1;
            IF v_role IS NULL THEN v_role := 'unknown'; v_epoch := 1; END IF;
            IF TG_OP = 'DELETE' THEN
                v_row := to_jsonb(OLD);
                v_pk_val := jsonb_build_object(v_pk_col, v_row -> v_pk_col);
                INSERT INTO public.ha_change_log (origin_db, epoch, table_name, op, pk_json, row_json)
                VALUES (v_role, v_epoch, TG_TABLE_NAME, 'D', v_pk_val, NULL);
                RETURN OLD;
            ELSIF TG_OP = 'UPDATE' THEN
                v_row := to_jsonb(NEW);
                v_pk_val := jsonb_build_object(v_pk_col, v_row -> v_pk_col);
                INSERT INTO public.ha_change_log (origin_db, epoch, table_name, op, pk_json, row_json)
                VALUES (v_role, v_epoch, TG_TABLE_NAME, 'U', v_pk_val, v_row);
                RETURN NEW;
            ELSE
                v_row := to_jsonb(NEW);
                v_pk_val := jsonb_build_object(v_pk_col, v_row -> v_pk_col);
                INSERT INTO public.ha_change_log (origin_db, epoch, table_name, op, pk_json, row_json)
                VALUES (v_role, v_epoch, TG_TABLE_NAME, 'I', v_pk_val, v_row);
                RETURN NEW;
            END IF;
        END;
        $$ LANGUAGE plpgsql;",
    ];
    for s in ddl {
        sqlx::query(s).execute(&mut *tx).await?;
    }

    sqlx::query(
        "INSERT INTO public.ha_sync_state (id, db_role, epoch, last_replicated_seq, status)
         VALUES (1, $1, 1, 0, 'ok')
         ON CONFLICT (id) DO UPDATE SET db_role = EXCLUDED.db_role",
    )
    .bind(role)
    .execute(&mut *tx)
    .await?;

    for (tbl, pk_col) in TABLE_ORDER {
        let exists: Option<i32> = sqlx::query_scalar(
            "SELECT 1 FROM pg_tables WHERE schemaname = 'public' AND tablename = $1",
        )
        .bind(tbl)
        .fetch_optional(&mut *tx)
        .await?;
        if exists.is_none() {
            continue;
        }
        let trig = format!("trg_ha_{tbl}");
        let has_trig: Option<i32> = sqlx::query_scalar(
            "SELECT 1 FROM pg_trigger t
             JOIN pg_class c ON c.oid = t.tgrelid
             JOIN pg_namespace n ON n.oid = c.relnamespace
             WHERE n.nspname = 'public' AND c.relname = $1 AND t.tgname = $2",
        )
        .bind(tbl)
        .bind(&trig)
        .fetch_optional(&mut *tx)
        .await?;
        if has_trig.is_none() {
            let create_t = format!(
                "CREATE TRIGGER \"{trig}\" AFTER INSERT OR UPDATE OR DELETE ON public.\"{tbl}\"
                 FOR EACH ROW EXECUTE FUNCTION public.ha_log_change('{pk_col}')"
            );
            sqlx::query(&create_t).execute(&mut *tx).await?;
        }
    }

    for (tbl, pk_col, seq_name) in INT_SEQUENCE_TABLES {
        align_sequence_strided(&mut tx, tbl, pk_col, seq_name, role).await?;
    }

    tx.commit().await?;
    tracing::info!("HA schema, triggers, and strided sequences ensured for role='{role}'");
    Ok(())
}

async fn align_sequence_strided(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    table: &str,
    pk_col: &str,
    seq_name: &str,
    role: &str,
) -> Result<(), sqlx::Error> {
    let seq_exists: Option<i32> = sqlx::query_scalar(
        "SELECT 1 FROM pg_sequences WHERE schemaname = 'public' AND sequencename = $1",
    )
    .bind(seq_name)
    .fetch_optional(&mut **tx)
    .await?;
    if seq_exists.is_none() {
        return Ok(());
    }
    let desired_mod: i64 = if role == "neon" { 1 } else { 0 };
    sqlx::query(&format!(
        "ALTER SEQUENCE public.\"{seq_name}\" INCREMENT BY 2 MINVALUE 1"
    ))
    .execute(&mut **tx)
    .await?;
    let max_id: Option<i64> = sqlx::query_scalar(&format!(
        "SELECT CAST(MAX(\"{pk_col}\") AS BIGINT) FROM public.\"{table}\""
    ))
    .fetch_one(&mut **tx)
    .await?;
    let next_val = match max_id {
        None => {
            if desired_mod == 1 {
                1
            } else {
                2
            }
        }
        Some(m) => {
            let mut nxt = m + 1;
            if nxt.rem_euclid(2) != desired_mod {
                nxt += 1;
            }
            nxt
        }
    };
    sqlx::query(&format!(
        "SELECT setval('public.\"{seq_name}\"', $1, false)"
    ))
    .bind(next_val)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

async fn get_table_columns(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    table: &str,
) -> Result<Vec<String>, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT column_name FROM information_schema.columns
         WHERE table_schema = 'public' AND table_name = $1 ORDER BY ordinal_position",
    )
    .bind(table)
    .fetch_all(&mut **tx)
    .await
}

async fn upsert_row_from_json(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    table: &str,
    pk_col: &str,
    row_json_str: &str,
    cols_cache: &mut HashMap<String, Vec<String>>,
) -> Result<(), sqlx::Error> {
    if !cols_cache.contains_key(table) {
        let cols = get_table_columns(tx, table).await?;
        cols_cache.insert(table.to_string(), cols);
    }
    let cols = &cols_cache[table];
    let col_list = cols
        .iter()
        .map(|c| format!("\"{c}\""))
        .collect::<Vec<_>>()
        .join(", ");
    let non_pk: Vec<String> = cols
        .iter()
        .filter(|c| c.as_str() != pk_col)
        .map(|c| format!("\"{c}\" = EXCLUDED.\"{c}\""))
        .collect();
    let conflict = if non_pk.is_empty() {
        format!("ON CONFLICT (\"{pk_col}\") DO NOTHING")
    } else {
        format!(
            "ON CONFLICT (\"{pk_col}\") DO UPDATE SET {}",
            non_pk.join(", ")
        )
    };
    let sql = format!(
        "INSERT INTO public.\"{table}\" ({col_list})
         SELECT {col_list} FROM jsonb_populate_record(NULL::public.\"{table}\", CAST($1 AS jsonb)) {conflict}"
    );
    sqlx::query(&sql)
        .bind(row_json_str)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

pub async fn compute_table_checksums(
    pool: &PgPool,
) -> Result<HashMap<String, (i64, String)>, sqlx::Error> {
    let mut tx = pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
        .execute(&mut *tx)
        .await?;
    let mut result = HashMap::new();
    for (tbl, pk_col) in TABLE_ORDER {
        let cnt: i64 = sqlx::query_scalar(&format!(
            "SELECT CAST(COUNT(*) AS BIGINT) FROM public.\"{tbl}\""
        ))
        .fetch_one(&mut *tx)
        .await?;
        let mut hasher = Sha256::new();
        if cnt > 0 {
            let rows: Vec<String> = sqlx::query_scalar(&format!(
                "SELECT to_jsonb(t)::text FROM public.\"{tbl}\" t ORDER BY t.\"{pk_col}\""
            ))
            .fetch_all(&mut *tx)
            .await?;
            for r in rows {
                hasher.update(r.as_bytes());
                hasher.update(b"\n");
            }
        }
        result.insert((*tbl).to_string(), (cnt, hex::encode(hasher.finalize())));
    }
    tx.commit().await?;
    Ok(result)
}

pub async fn sync_full_snapshot(
    source: &PgPool,
    target: &PgPool,
    source_role: &str,
    target_role: &str,
) -> Result<HashMap<String, usize>, String> {
    let mut stx = source.begin().await.map_err(|e| e.to_string())?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
        .execute(&mut *stx)
        .await
        .map_err(|e| e.to_string())?;
    let src_max_seq: i64 = sqlx::query_scalar(
        "SELECT CAST(COALESCE(MAX(seq), 0) AS BIGINT) FROM public.ha_change_log WHERE origin_db = $1",
    )
    .bind(source_role)
    .fetch_one(&mut *stx)
    .await
    .map_err(|e| e.to_string())?;

    let mut snapshot: HashMap<&str, Vec<Value>> = HashMap::new();
    let mut counts = HashMap::new();
    for (tbl, pk_col) in TABLE_ORDER {
        let rows: Vec<String> = sqlx::query_scalar(&format!(
            "SELECT to_jsonb(t)::text FROM public.\"{tbl}\" t ORDER BY t.\"{pk_col}\""
        ))
        .fetch_all(&mut *stx)
        .await
        .map_err(|e| e.to_string())?;
        let parsed: Vec<Value> = rows
            .into_iter()
            .filter_map(|s| serde_json::from_str(&s).ok())
            .collect();
        counts.insert((*tbl).to_string(), parsed.len());
        snapshot.insert(*tbl, parsed);
    }
    stx.commit().await.map_err(|e| e.to_string())?;

    let mut ttx = target.begin().await.map_err(|e| e.to_string())?;
    sqlx::query("SET LOCAL ha.replaying = 'on'")
        .execute(&mut *ttx)
        .await
        .map_err(|e| e.to_string())?;
    sqlx::query("SET LOCAL lock_timeout = '10s'")
        .execute(&mut *ttx)
        .await
        .map_err(|e| e.to_string())?;

    let trunc_list = TABLE_ORDER
        .iter()
        .map(|(t, _)| format!("public.\"{t}\""))
        .collect::<Vec<_>>()
        .join(", ");
    sqlx::query(&format!("TRUNCATE TABLE {trunc_list} CASCADE"))
        .execute(&mut *ttx)
        .await
        .map_err(|e| e.to_string())?;

    let mut cols_cache = HashMap::new();
    for (tbl, pk_col) in TABLE_ORDER {
        let Some(rows) = snapshot.get(tbl) else {
            continue;
        };
        if *tbl == "folders" {
            let mut remaining = rows.clone();
            let mut inserted: HashSet<i64> = HashSet::new();
            while !remaining.is_empty() {
                let mut next_wave = Vec::new();
                let mut still_rem = Vec::new();
                for r in remaining {
                    let pid = r.get("parent_id").and_then(|v| v.as_i64());
                    if pid.is_none() || pid.is_some_and(|p| inserted.contains(&p)) {
                        next_wave.push(r);
                    } else {
                        still_rem.push(r);
                    }
                }
                if next_wave.is_empty() {
                    return Err(
                        "Cycle or missing parent_id detected in folders snapshot".to_string()
                    );
                }
                for r in next_wave {
                    let s = serde_json::to_string(&r).map_err(|e| e.to_string())?;
                    upsert_row_from_json(&mut ttx, tbl, pk_col, &s, &mut cols_cache)
                        .await
                        .map_err(|e| e.to_string())?;
                    if let Some(id) = r.get("id").and_then(|v| v.as_i64()) {
                        inserted.insert(id);
                    }
                }
                remaining = still_rem;
            }
        } else {
            for r in rows {
                let s = serde_json::to_string(r).map_err(|e| e.to_string())?;
                upsert_row_from_json(&mut ttx, tbl, pk_col, &s, &mut cols_cache)
                    .await
                    .map_err(|e| e.to_string())?;
            }
        }
    }

    for (tbl, pk_col, seq_name) in INT_SEQUENCE_TABLES {
        align_sequence_strided(&mut ttx, tbl, pk_col, seq_name, target_role)
            .await
            .map_err(|e| e.to_string())?;
    }

    sqlx::query(
        "UPDATE public.ha_sync_state SET last_replicated_seq = $1, last_backup_at = now(),
         last_checksum_at = now(), last_checksum_ok = TRUE, status = 'ok', details = NULL WHERE id = 1",
    )
    .bind(src_max_seq)
    .execute(&mut *ttx)
    .await
    .map_err(|e| e.to_string())?;

    ttx.commit().await.map_err(|e| e.to_string())?;
    Ok(counts)
}

pub async fn replay_change_log(
    source: &PgPool,
    target: &PgPool,
    source_role: &str,
    target_role: &str,
    batch_limit: i64,
    record_conflicts_on: Option<&PgPool>,
) -> Value {
    let last_seq: i64 = sqlx::query_scalar(
        "SELECT COALESCE(last_replicated_seq, 0) FROM public.ha_sync_state WHERE id = 1",
    )
    .fetch_optional(target)
    .await
    .ok()
    .flatten()
    .unwrap_or(0);

    let events = match sqlx::query(
        "SELECT seq, table_name, op, pk_json::text AS pk_txt, row_json::text AS row_txt
         FROM public.ha_change_log WHERE origin_db = $1 AND seq > $2 ORDER BY seq ASC LIMIT $3",
    )
    .bind(source_role)
    .bind(last_seq)
    .bind(batch_limit)
    .fetch_all(source)
    .await
    {
        Ok(e) => e,
        Err(e) => {
            return json!({ "applied": 0, "last_seq": last_seq, "conflict": false, "error": e.to_string() });
        }
    };

    if events.is_empty() {
        let _ = sqlx::query("UPDATE public.ha_sync_state SET last_backup_at = now() WHERE id = 1")
            .execute(target)
            .await;
        return json!({ "applied": 0, "last_seq": last_seq, "conflict": false, "error": null });
    }

    let mut ttx = match target.begin().await {
        Ok(t) => t,
        Err(e) => {
            return json!({ "applied": 0, "last_seq": last_seq, "conflict": false, "error": e.to_string() });
        }
    };
    let _ = sqlx::query("SET LOCAL ha.replaying = 'on'")
        .execute(&mut *ttx)
        .await;
    let _ = sqlx::query("SET LOCAL lock_timeout = '5s'")
        .execute(&mut *ttx)
        .await;

    let pk_map: HashMap<&str, &str> = TABLE_ORDER.iter().copied().collect();
    let mut cols_cache = HashMap::new();
    let mut new_last_seq = last_seq;
    let mut applied = 0i64;

    for ev in &events {
        let seq: i64 = ev.get("seq");
        let tbl: String = ev.get("table_name");
        let op: String = ev.get("op");
        let pk_txt: String = ev.get("pk_txt");
        let row_txt: Option<String> = ev.try_get("row_txt").ok().flatten();

        let Some(pk_col) = pk_map.get(tbl.as_str()) else {
            new_last_seq = seq;
            continue;
        };

        let step_res: Result<(), sqlx::Error> = match op.trim() {
            "I" | "U" => match row_txt.as_deref() {
                Some(rj) => upsert_row_from_json(&mut ttx, &tbl, pk_col, rj, &mut cols_cache).await,
                None => Ok(()),
            },
            "D" => {
                let pk_val: Value = serde_json::from_str(&pk_txt).unwrap_or(Value::Null);
                let del_sql = format!("DELETE FROM public.\"{tbl}\" WHERE \"{pk_col}\" = $1");
                match &pk_val[pk_col] {
                    Value::Number(n) if n.is_i64() => sqlx::query(&del_sql)
                        .bind(n.as_i64().unwrap() as i32)
                        .execute(&mut *ttx)
                        .await
                        .map(|_| ()),
                    Value::String(s) => sqlx::query(&del_sql)
                        .bind(s)
                        .execute(&mut *ttx)
                        .await
                        .map(|_| ()),
                    _ => Ok(()),
                }
            }
            _ => Ok(()),
        };

        if let Err(e) = step_res {
            let err_msg = e.to_string();
            let is_conn = is_connectivity_error(&err_msg);
            if !is_conn {
                let cpool = record_conflicts_on.unwrap_or(source);
                let _ = sqlx::query(
                    "INSERT INTO public.ha_conflicts (source_db, target_db, table_name, op, pk_json, row_json, error_message)
                     VALUES ($1, $2, $3, $4, CAST($5 AS jsonb), CAST($6 AS jsonb), $7)",
                )
                .bind(source_role)
                .bind(target_role)
                .bind(&tbl)
                .bind(op.trim())
                .bind(&pk_txt)
                .bind(&row_txt)
                .bind(&err_msg)
                .execute(cpool)
                .await;
            }
            return json!({ "applied": 0, "last_seq": last_seq, "conflict": !is_conn, "error": err_msg });
        }

        new_last_seq = seq;
        applied += 1;
    }

    for (tbl, pk_col, seq_name) in INT_SEQUENCE_TABLES {
        let _ = align_sequence_strided(&mut ttx, tbl, pk_col, seq_name, target_role).await;
    }
    let _ = sqlx::query(
        "UPDATE public.ha_sync_state SET last_replicated_seq = $1, last_backup_at = now(), status = 'ok', details = NULL WHERE id = 1",
    )
    .bind(new_last_seq)
    .execute(&mut *ttx)
    .await;

    if let Err(e) = ttx.commit().await {
        return json!({ "applied": 0, "last_seq": last_seq, "conflict": false, "error": e.to_string() });
    }
    json!({ "applied": applied, "last_seq": new_last_seq, "conflict": false, "error": null })
}

async fn prune_replicated_change_log(
    source: &PgPool,
    target: &PgPool,
    source_role: &str,
    retain_days: i32,
) -> Result<u64, sqlx::Error> {
    let confirmed: i64 = sqlx::query_scalar(
        "SELECT COALESCE(last_replicated_seq, 0) FROM public.ha_sync_state WHERE id = 1",
    )
    .fetch_optional(target)
    .await?
    .unwrap_or(0);
    if confirmed <= 0 {
        return Ok(0);
    }
    let res = sqlx::query(
        "DELETE FROM public.ha_change_log WHERE origin_db = $1 AND seq <= $2
         AND created_at < now() - make_interval(days => $3)",
    )
    .bind(source_role)
    .bind(confirmed)
    .bind(retain_days)
    .execute(source)
    .await?;
    Ok(res.rows_affected())
}

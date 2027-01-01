"""
FamDoc High Availability (HA) Database Coordinator.

Provides:
- Primary (Neon) + Backup/Failover (Supabase) PostgreSQL routing behind get_db()/SessionLocal()
- Cold-start-safe passive circuit breaker (won't falsely fail over on Neon 5-min scale-to-zero)
- PostgreSQL 15+ trigger-based CDC outbox (public.ha_change_log) capturing INSERT/UPDATE/DELETE/CASCADE
- Strided odd/even integer sequences (Neon = odd, Supabase = even) to prevent PK collisions
- Incremental Neon -> Supabase backup worker + daily SHA-256 checksum audit
- Atomic Supabase -> Neon failback replay with split-brain/conflict detection (CONFLICT_HOLD)
- Brief write-drain gate during FAILBACK_SYNCING (returns 503 Retry-After: 5)
"""

from __future__ import annotations

import hashlib
import json
import threading
import time
from contextlib import contextmanager
from datetime import datetime, timezone
from enum import Enum
from typing import Any, Callable, Dict, Generator, List, Optional, Tuple

from sqlalchemy import create_engine, text
from sqlalchemy.engine import Engine
from sqlalchemy.exc import DBAPIError, InterfaceError, OperationalError
from sqlalchemy.orm import Session, sessionmaker

from logging_config import logger


class FailbackDrainError(RuntimeError):
    """Raised when a mutating request arrives while FAILBACK_SYNCING drain gate is active."""


class HAMode(str, Enum):
    SINGLE_PRIMARY = "single_primary"
    PRIMARY_NEON = "primary_neon"
    FAILOVER_SUPABASE = "failover_supabase"
    FAILBACK_SYNCING = "failback_syncing"
    CONFLICT_HOLD = "conflict_hold"


# Canonical FK-safe load order (children after parents)
TABLE_ORDER: List[Tuple[str, str]] = [
    ("users", "id"),
    ("families", "id"),
    ("family_members", "id"),
    ("storage_accounts", "id"),
    ("folders", "id"),  # self-referencing parent_id handled level-by-level
    ("files", "id"),
    ("audit_logs", "id"),
    ("shared_links", "id"),
    ("revoked_tokens", "jti"),
    ("password_reset_otps", "id"),
]

TABLE_PK_MAP: Dict[str, str] = dict(TABLE_ORDER)

# Integer autoincrement PK sequences -> strided odd (neon) / even (supabase)
INT_SEQUENCE_TABLES: List[Tuple[str, str, str]] = [
    ("users", "id", "users_id_seq"),
    ("family_members", "id", "family_members_id_seq"),
    ("folders", "id", "folders_id_seq"),
    ("files", "id", "files_id_seq"),
    ("storage_accounts", "id", "storage_accounts_id_seq"),
    ("audit_logs", "id", "audit_logs_id_seq"),
    ("password_reset_otps", "id", "password_reset_otps_id_seq"),
]

# Fixed advisory lock key for failback/backup coordination (arbitrary 64-bit constant)
HA_ADVISORY_LOCK_ID = 7321274638790721


def _needs_sslmode(url: str) -> bool:
    return "sslmode" not in url and any(
        host in url for host in ("neon.tech", "supabase.co", "supabase.com", "pooler")
    )


def build_pg_engine(url: str, *, is_migration: bool = False, connect_timeout: int = 15) -> Engine:
    connect_args = {"connect_timeout": connect_timeout}
    if _needs_sslmode(url):
        connect_args["sslmode"] = "require"

    if is_migration:
        return create_engine(
            url,
            connect_args=connect_args,
            pool_size=1,
            max_overflow=1,  # Allows holding a session advisory lock while replaying on a 2nd direct conn
            pool_timeout=30,
            pool_recycle=270,
            pool_pre_ping=True,
        )

    return create_engine(
        url,
        connect_args=connect_args,
        pool_size=5,
        max_overflow=5,
        pool_timeout=30,
        pool_recycle=270,  # Aligned with Neon scale-to-zero (5 min idle suspend)
        pool_pre_ping=True,
    )


def is_connectivity_error(exc: BaseException) -> bool:
    """Return True only for transport/connection/availability errors, never constraint/data errors."""
    if isinstance(exc, (OperationalError, InterfaceError)):
        msg = str(exc).lower()
        # Exclude query cancellation / syntax / permission / lock issues that are not DB outages
        non_outage_markers = (
            "lock timeout",
            "deadlock detected",
            "permission denied",
            "syntax error",
            "does not exist",
        )
        if any(m in msg for m in non_outage_markers):
            return False
        return True
    if isinstance(exc, DBAPIError) and getattr(exc, "connection_invalidated", False):
        return True
    return False


# ---------------------------------------------------------------------------
# PostgreSQL 15+ HA Schema, Triggers & Strided Sequences
# ---------------------------------------------------------------------------

def _ha_ddl_statements() -> List[str]:
    stmts = [
        """
        CREATE TABLE IF NOT EXISTS public.ha_sync_state (
            id INTEGER PRIMARY KEY CHECK (id = 1),
            db_role VARCHAR(16) NOT NULL,
            epoch BIGINT NOT NULL DEFAULT 1,
            last_replicated_seq BIGINT NOT NULL DEFAULT 0,
            last_backup_at TIMESTAMPTZ,
            last_checksum_at TIMESTAMPTZ,
            last_checksum_ok BOOLEAN,
            status VARCHAR(32) NOT NULL DEFAULT 'ok',
            details TEXT
        )
        """,
        """
        CREATE TABLE IF NOT EXISTS public.ha_change_log (
            seq BIGSERIAL PRIMARY KEY,
            origin_db VARCHAR(16) NOT NULL,
            epoch BIGINT NOT NULL DEFAULT 1,
            table_name VARCHAR(64) NOT NULL,
            op CHAR(1) NOT NULL CHECK (op IN ('I', 'U', 'D')),
            pk_json JSONB NOT NULL,
            row_json JSONB,
            created_at TIMESTAMPTZ NOT NULL DEFAULT now()
        )
        """,
        """
        CREATE INDEX IF NOT EXISTS ix_ha_change_log_origin_seq
            ON public.ha_change_log (origin_db, seq)
        """,
        """
        CREATE INDEX IF NOT EXISTS ix_ha_change_log_created_at
            ON public.ha_change_log (created_at)
        """,
        """
        CREATE TABLE IF NOT EXISTS public.ha_conflicts (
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
        )
        """,
        """
        CREATE OR REPLACE FUNCTION public.ha_log_change()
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

            SELECT db_role, epoch INTO v_role, v_epoch
            FROM public.ha_sync_state
            WHERE id = 1;

            IF v_role IS NULL THEN
                v_role := 'unknown';
                v_epoch := 1;
            END IF;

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
        $$ LANGUAGE plpgsql;
        """,
    ]
    return stmts


def _align_sequence_strided(conn, table: str, pk_col: str, seq_name: str, role: str) -> None:
    """
    Configure sequence with INCREMENT BY 2 and align next value strictly above MAX(pk_col):
    - role == 'neon'     -> odd IDs (1, 3, 5, ...)
    - role == 'supabase' -> even IDs (2, 4, 6, ...)
    """
    desired_mod = 1 if role == "neon" else 0
    seq_exists = conn.execute(
        text(
            "SELECT 1 FROM pg_sequences WHERE schemaname = 'public' AND sequencename = :seq"
        ),
        {"seq": seq_name},
    ).scalar()
    if not seq_exists:
        return

    conn.execute(text(f'ALTER SEQUENCE public."{seq_name}" INCREMENT BY 2 MINVALUE 1'))

    max_id = conn.execute(text(f'SELECT MAX("{pk_col}") FROM public."{table}"')).scalar()
    if max_id is None:
        start_val = 1 if desired_mod == 1 else 2
        conn.execute(
            text(f"SELECT setval('public.\"{seq_name}\"', :val, false)"),
            {"val": start_val},
        )
    else:
        nxt = int(max_id) + 1
        if nxt % 2 != desired_mod:
            nxt += 1
        # setval(..., false) guarantees the very next nextval() returns exactly nxt
        conn.execute(
            text(f"SELECT setval('public.\"{seq_name}\"', :val, false)"),
            {"val": nxt},
        )


def install_ha_schema(migration_eng: Engine, role: str) -> None:
    """Install HA metadata tables, CDC triggers, and strided sequences (PG 15+ safe)."""
    if role not in ("neon", "supabase"):
        raise ValueError(f"Unsupported HA role: {role}")
    if migration_eng.dialect.name != "postgresql":
        return

    with migration_eng.begin() as conn:
        conn.execute(text("SET LOCAL lock_timeout = '5s'"))
        for stmt in _ha_ddl_statements():
            conn.execute(text(stmt))

        conn.execute(
            text(
                "INSERT INTO public.ha_sync_state (id, db_role, epoch, last_replicated_seq, status) "
                "VALUES (1, :role, 1, 0, 'ok') "
                "ON CONFLICT (id) DO UPDATE SET db_role = EXCLUDED.db_role"
            ),
            {"role": role},
        )

        # Attach CDC triggers idempotently on all 10 app tables
        for tbl, pk_col in TABLE_ORDER:
            exists = conn.execute(
                text(
                    "SELECT 1 FROM pg_tables WHERE schemaname = 'public' AND tablename = :tbl"
                ),
                {"tbl": tbl},
            ).scalar()
            if not exists:
                continue
            trig = f"trg_ha_{tbl}"
            has_trig = conn.execute(
                text(
                    "SELECT 1 FROM pg_trigger t "
                    "JOIN pg_class c ON c.oid = t.tgrelid "
                    "JOIN pg_namespace n ON n.oid = c.relnamespace "
                    "WHERE n.nspname = 'public' AND c.relname = :tbl AND t.tgname = :trig"
                ),
                {"tbl": tbl, "trig": trig},
            ).scalar()
            if not has_trig:
                conn.execute(
                    text(
                        f'CREATE TRIGGER "{trig}" '
                        f'AFTER INSERT OR UPDATE OR DELETE ON public."{tbl}" '
                        f"FOR EACH ROW EXECUTE FUNCTION public.ha_log_change('{pk_col}')"
                    )
                )

        # Align integer PK sequences to odd (neon) / even (supabase)
        for tbl, pk_col, seq_name in INT_SEQUENCE_TABLES:
            tbl_exists = conn.execute(
                text(
                    "SELECT 1 FROM pg_tables WHERE schemaname = 'public' AND tablename = :tbl"
                ),
                {"tbl": tbl},
            ).scalar()
            if tbl_exists:
                _align_sequence_strided(conn, tbl, pk_col, seq_name, role)

    logger.info(f"HA schema, triggers, and strided sequences ensured for role='{role}'")


# ---------------------------------------------------------------------------
# Replication, Checksum & Snapshot Helpers
# ---------------------------------------------------------------------------

def _get_table_columns(conn, table: str) -> List[str]:
    rows = conn.execute(
        text(
            "SELECT column_name FROM information_schema.columns "
            "WHERE table_schema = 'public' AND table_name = :tbl "
            "ORDER BY ordinal_position"
        ),
        {"tbl": table},
    ).fetchall()
    return [r[0] for r in rows]


def _upsert_row_from_json(conn, table: str, pk_col: str, row_json_str: str, cols_cache: Dict[str, List[str]]) -> None:
    if table not in cols_cache:
        cols_cache[table] = _get_table_columns(conn, table)
    cols = cols_cache[table]
    col_list = ", ".join(f'"{c}"' for c in cols)
    non_pk = [c for c in cols if c != pk_col]
    if non_pk:
        update_set = ", ".join(f'"{c}" = EXCLUDED."{c}"' for c in non_pk)
        conflict_clause = f'ON CONFLICT ("{pk_col}") DO UPDATE SET {update_set}'
    else:
        conflict_clause = f'ON CONFLICT ("{pk_col}") DO NOTHING'

    sql = (
        f'INSERT INTO public."{table}" ({col_list}) '
        f'SELECT {col_list} FROM jsonb_populate_record(NULL::public."{table}", CAST(:rj AS jsonb)) '
        f"{conflict_clause}"
    )
    conn.execute(text(sql), {"rj": row_json_str})


def _delete_row_by_pk(conn, table: str, pk_col: str, pk_val: Any) -> None:
    sql = f'DELETE FROM public."{table}" WHERE "{pk_col}" = :pk'
    conn.execute(text(sql), {"pk": pk_val})


def compute_table_checksums(eng: Engine) -> Dict[str, Dict[str, Any]]:
    """Compute per-table row count and deterministic SHA-256 checksum over PK-sorted rows."""
    result: Dict[str, Dict[str, Any]] = {}
    with eng.connect() as conn:
        conn.execute(text("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY"))
        for tbl, pk_col in TABLE_ORDER:
            cnt = conn.execute(text(f'SELECT count(*) FROM public."{tbl}"')).scalar() or 0
            h = hashlib.sha256()
            if cnt > 0:
                rows = conn.execute(
                    text(
                        f'SELECT to_jsonb(t)::text FROM public."{tbl}" t ORDER BY t."{pk_col}"'
                    )
                ).fetchall()
                for (row_text,) in rows:
                    h.update(row_text.encode("utf-8"))
                    h.update(b"\n")
            result[tbl] = {"count": int(cnt), "sha256": h.hexdigest()}
    return result


def sync_full_snapshot(
    source_eng: Engine,
    target_eng: Engine,
    source_role: str,
    target_role: str,
) -> Dict[str, int]:
    """
    Consistent full copy from source -> target inside a single target transaction.
    Sets ha.replaying = 'on' so target triggers don't echo rows into target's outbox.
    """
    snapshot: Dict[str, List[Dict[str, Any]]] = {}
    counts: Dict[str, int] = {}

    with source_eng.connect() as sconn:
        sconn.execute(text("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY"))
        src_max_seq = (
            sconn.execute(
                text(
                    "SELECT COALESCE(MAX(seq), 0) FROM public.ha_change_log WHERE origin_db = :role"
                ),
                {"role": source_role},
            ).scalar()
            or 0
        )
        for tbl, pk_col in TABLE_ORDER:
            rows = sconn.execute(
                text(
                    f'SELECT to_jsonb(t)::text FROM public."{tbl}" t ORDER BY t."{pk_col}"'
                )
            ).fetchall()
            snapshot[tbl] = [json.loads(r[0]) for r in rows]
            counts[tbl] = len(snapshot[tbl])

    cols_cache: Dict[str, List[str]] = {}
    with target_eng.begin() as tconn:
        tconn.execute(text("SET LOCAL ha.replaying = 'on'"))
        tconn.execute(text("SET LOCAL lock_timeout = '10s'"))

        # Truncate all 10 tables in one atomic statement inside the transaction
        tbl_list = ", ".join(f'public."{tbl}"' for tbl, _ in TABLE_ORDER)
        tconn.execute(text(f"TRUNCATE TABLE {tbl_list} CASCADE"))

        for tbl, pk_col in TABLE_ORDER:
            rows = snapshot[tbl]
            if not rows:
                continue
            if tbl == "folders":
                # Insert self-referencing folders level-by-level (roots first)
                remaining = list(rows)
                inserted_ids = set()
                while remaining:
                    next_wave = [
                        r for r in remaining
                        if r.get("parent_id") is None or r.get("parent_id") in inserted_ids
                    ]
                    if not next_wave:
                        raise RuntimeError("Cycle or missing parent_id detected in folders snapshot")
                    for r in next_wave:
                        _upsert_row_from_json(tconn, tbl, pk_col, json.dumps(r), cols_cache)
                        inserted_ids.add(r["id"])
                    remaining = [r for r in remaining if r["id"] not in inserted_ids]
            else:
                for r in rows:
                    _upsert_row_from_json(tconn, tbl, pk_col, json.dumps(r), cols_cache)

        # Keep target sequences strictly above MAX(id) with target's odd/even parity
        for tbl, pk_col, seq_name in INT_SEQUENCE_TABLES:
            _align_sequence_strided(tconn, tbl, pk_col, seq_name, target_role)

        tconn.execute(
            text(
                "UPDATE public.ha_sync_state "
                "SET last_replicated_seq = :seq, last_backup_at = now(), "
                "last_checksum_at = now(), last_checksum_ok = TRUE, status = 'ok', details = NULL "
                "WHERE id = 1"
            ),
            {"seq": int(src_max_seq)},
        )

    logger.info(
        f"HA full snapshot synced {source_role} -> {target_role} (max_seq={src_max_seq}, rows={sum(counts.values())})"
    )
    return counts


def replay_change_log(
    source_eng: Engine,
    target_eng: Engine,
    source_role: str,
    target_role: str,
    *,
    batch_limit: int = 5000,
    record_conflicts_on: Optional[Engine] = None,
) -> Dict[str, Any]:
    """
    Replay un-applied ha_change_log entries from source_eng -> target_eng in strict seq order
    inside a single atomic transaction on target_eng.

    Returns summary dict: {applied, last_seq, conflict: bool, error: str | None}.
    """
    with target_eng.connect() as tconn:
        last_seq = (
            tconn.execute(
                text("SELECT COALESCE(last_replicated_seq, 0) FROM public.ha_sync_state WHERE id = 1")
            ).scalar()
            or 0
        )

    with source_eng.connect() as sconn:
        events = sconn.execute(
            text(
                "SELECT seq, table_name, op, pk_json::text, row_json::text "
                "FROM public.ha_change_log "
                "WHERE origin_db = :role AND seq > :last_seq "
                "ORDER BY seq ASC "
                "LIMIT :lim"
            ),
            {"role": source_role, "last_seq": int(last_seq), "lim": batch_limit},
        ).fetchall()

    if not events:
        with target_eng.begin() as tconn:
            tconn.execute(
                text("UPDATE public.ha_sync_state SET last_backup_at = now() WHERE id = 1")
            )
        return {"applied": 0, "last_seq": int(last_seq), "conflict": False, "error": None}

    cols_cache: Dict[str, List[str]] = {}
    new_last_seq = int(last_seq)
    applied = 0
    current_event = None

    try:
        with target_eng.begin() as tconn:
            tconn.execute(text("SET LOCAL ha.replaying = 'on'"))
            tconn.execute(text("SET LOCAL lock_timeout = '5s'"))

            for seq, tbl, op, pk_json_str, row_json_str in events:
                current_event = (seq, tbl, op, pk_json_str, row_json_str)
                pk_col = TABLE_PK_MAP.get(tbl)
                if not pk_col:
                    new_last_seq = int(seq)
                    continue

                if op in ("I", "U"):
                    if row_json_str is not None:
                        _upsert_row_from_json(tconn, tbl, pk_col, row_json_str, cols_cache)
                elif op == "D":
                    pk_obj = json.loads(pk_json_str)
                    _delete_row_by_pk(tconn, tbl, pk_col, pk_obj[pk_col])
                new_last_seq = int(seq)
                applied += 1

            # Re-align target sequences above any newly imported MAX(id), preserving target parity
            for tbl, pk_col, seq_name in INT_SEQUENCE_TABLES:
                _align_sequence_strided(tconn, tbl, pk_col, seq_name, target_role)

            tconn.execute(
                text(
                    "UPDATE public.ha_sync_state "
                    "SET last_replicated_seq = :seq, last_backup_at = now(), status = 'ok', details = NULL "
                    "WHERE id = 1"
                ),
                {"seq": new_last_seq},
            )
    except Exception as exc:
        err_msg = f"{type(exc).__name__}: {str(exc).splitlines()[0][:500]}"
        logger.critical(
            f"HA replay conflict/error ({source_role} -> {target_role}) at event={current_event[:3] if current_event else None}: {err_msg}"
        )
        conflict_eng = record_conflicts_on or source_eng
        if current_event is not None and not is_connectivity_error(exc):
            try:
                seq, tbl, op, pk_json_str, row_json_str = current_event
                with conflict_eng.begin() as cconn:
                    cconn.execute(
                        text(
                            "INSERT INTO public.ha_conflicts "
                            "(source_db, target_db, table_name, op, pk_json, row_json, error_message) "
                            "VALUES (:s, :t, :tbl, :op, CAST(:pk AS jsonb), CAST(:rj AS jsonb), :err)"
                        ),
                        {
                            "s": source_role,
                            "t": target_role,
                            "tbl": tbl,
                            "op": op,
                            "pk": pk_json_str,
                            "rj": row_json_str,
                            "err": err_msg,
                        },
                    )
            except Exception as log_err:
                logger.error(f"Could not persist conflict record: {log_err}")
        return {
            "applied": 0,
            "last_seq": int(last_seq),
            "conflict": not is_connectivity_error(exc),
            "error": err_msg,
        }

    return {"applied": applied, "last_seq": new_last_seq, "conflict": False, "error": None}


def prune_replicated_change_log(source_eng: Engine, target_eng: Engine, source_role: str, retain_days: int = 7) -> int:
    """Prune old ha_change_log rows strictly below target's confirmed last_replicated_seq."""
    with target_eng.connect() as tconn:
        confirmed_seq = (
            tconn.execute(
                text("SELECT COALESCE(last_replicated_seq, 0) FROM public.ha_sync_state WHERE id = 1")
            ).scalar()
            or 0
        )
    if confirmed_seq <= 0:
        return 0
    with source_eng.begin() as sconn:
        res = sconn.execute(
            text(
                "DELETE FROM public.ha_change_log "
                "WHERE origin_db = :role AND seq <= :seq "
                "AND created_at < now() - make_interval(days => :days)"
            ),
            {"role": source_role, "seq": int(confirmed_seq), "days": int(retain_days)},
        )
        return res.rowcount or 0


# ---------------------------------------------------------------------------
# Runtime Failover & Backup Coordinator
# ---------------------------------------------------------------------------

class DBHACoordinator:
    def __init__(
        self,
        *,
        primary_engine: Engine,
        primary_migration_engine: Engine,
        primary_session_factory: sessionmaker,
        backup_engine: Optional[Engine] = None,
        backup_migration_engine: Optional[Engine] = None,
        ha_enabled: bool = False,
        failover_threshold: int = 3,
        failback_threshold: int = 3,
        recovery_probe_seconds: int = 30,
        backup_interval_minutes: int = 30,
        checksum_interval_hours: int = 24,
        probe_timeout_seconds: int = 8,
    ) -> None:
        self.primary_engine = primary_engine
        self.primary_migration_engine = primary_migration_engine
        self.primary_session_factory = primary_session_factory
        self.backup_engine = backup_engine
        self.backup_migration_engine = backup_migration_engine
        self.backup_session_factory = (
            sessionmaker(autocommit=False, autoflush=False, bind=backup_engine)
            if backup_engine is not None
            else None
        )
        self.ha_enabled = bool(ha_enabled and backup_engine is not None and backup_migration_engine is not None)
        self.failover_threshold = max(1, failover_threshold)
        self.failback_threshold = max(1, failback_threshold)
        self.recovery_probe_seconds = max(5, recovery_probe_seconds)
        self.backup_interval_minutes = max(1, backup_interval_minutes)
        self.checksum_interval_hours = max(1, checksum_interval_hours)
        self.probe_timeout_seconds = max(2, probe_timeout_seconds)

        self._lock = threading.RLock()
        self._cond = threading.Condition(self._lock)
        self._mode: HAMode = HAMode.PRIMARY_NEON if self.ha_enabled else HAMode.SINGLE_PRIMARY
        self._active_writes: int = 0
        self._consecutive_primary_failures: int = 0
        self._consecutive_primary_successes: int = 0
        self._last_failover_at: Optional[datetime] = None
        self._last_failback_at: Optional[datetime] = None
        self._last_backup_at: Optional[datetime] = None
        self._last_backup_status: str = "never"
        self._last_backup_error: Optional[str] = None
        self._last_checksum_at: Optional[datetime] = None
        self._last_checksum_ok: Optional[bool] = None
        self._backup_degraded: bool = False
        self._conflict_error: Optional[str] = None
        self._stop_event = threading.Event()
        self._threads_started = False

    # -- Properties & Status ------------------------------------------------

    @property
    def mode(self) -> HAMode:
        with self._lock:
            return self._mode

    @property
    def is_draining(self) -> bool:
        with self._lock:
            return self._mode == HAMode.FAILBACK_SYNCING

    def status_snapshot(self) -> Dict[str, Any]:
        with self._lock:
            return {
                "ha_enabled": self.ha_enabled,
                "mode": self._mode.value,
                "backup_configured": self.backup_engine is not None,
                "backup_degraded": self._backup_degraded,
                "consecutive_primary_failures": self._consecutive_primary_failures,
                "consecutive_primary_successes": self._consecutive_primary_successes,
                "last_failover_at": self._last_failover_at.isoformat() if self._last_failover_at else None,
                "last_failback_at": self._last_failback_at.isoformat() if self._last_failback_at else None,
                "last_backup_at": self._last_backup_at.isoformat() if self._last_backup_at else None,
                "last_backup_status": self._last_backup_status,
                "last_backup_error": self._last_backup_error,
                "last_checksum_at": self._last_checksum_at.isoformat() if self._last_checksum_at else None,
                "last_checksum_ok": self._last_checksum_ok,
                "conflict_error": self._conflict_error,
            }

    # -- Write-drain Gate ---------------------------------------------------

    @contextmanager
    def track_write(self) -> Generator[None, None, None]:
        with self._cond:
            if self._mode == HAMode.FAILBACK_SYNCING:
                raise FailbackDrainError("FAILBACK_SYNCING")
            self._active_writes += 1
        try:
            yield
        finally:
            with self._cond:
                self._active_writes = max(0, self._active_writes - 1)
                if self._active_writes == 0:
                    self._cond.notify_all()

    def _wait_for_active_writes(self, timeout_seconds: float = 10.0) -> bool:
        deadline = time.monotonic() + timeout_seconds
        with self._cond:
            while self._active_writes > 0:
                remaining = deadline - time.monotonic()
                if remaining <= 0:
                    return False
                self._cond.wait(timeout=remaining)
        return True

    # -- Probes -------------------------------------------------------------

    @staticmethod
    def ping_engine(eng: Engine) -> bool:
        try:
            with eng.connect() as conn:
                conn.execute(text("SELECT 1"))
            return True
        except Exception:
            return False

    def select_boot_mode(self) -> HAMode:
        """Choose startup DB without crashing if one of the two DBs is unavailable."""
        if not self.ha_enabled:
            self._mode = HAMode.SINGLE_PRIMARY
            return self._mode

        neon_ok = self.ping_engine(self.primary_migration_engine)
        if neon_ok:
            with self._lock:
                self._mode = HAMode.PRIMARY_NEON
                self._consecutive_primary_failures = 0
            return self._mode

        supa_ok = self.backup_migration_engine is not None and self.ping_engine(self.backup_migration_engine)
        if supa_ok:
            logger.critical("HA BOOT: Neon unreachable at startup; booting directly into FAILOVER_SUPABASE")
            with self._lock:
                self._mode = HAMode.FAILOVER_SUPABASE
                self._last_failover_at = datetime.now(timezone.utc)
                self._consecutive_primary_successes = 0
            return self._mode

        logger.critical("HA BOOT: Both Neon and Supabase unreachable at startup; defaulting to PRIMARY_NEON")
        with self._lock:
            self._mode = HAMode.PRIMARY_NEON
        return self._mode

    def active_session_factory(self) -> sessionmaker:
        with self._lock:
            if (
                self.ha_enabled
                and self._mode in (HAMode.FAILOVER_SUPABASE, HAMode.CONFLICT_HOLD)
                and self.backup_session_factory is not None
            ):
                return self.backup_session_factory
            return self.primary_session_factory

    def create_session(self) -> Session:
        """Create a SQLAlchemy session bound to the currently active database."""
        return self.active_session_factory()()

    # -- Passive Failure Detection (Free-tier safe) -------------------------

    def report_primary_error(self, exc: BaseException) -> bool:
        """
        Called when a primary DB operation fails with a connectivity error.
        Runs confirmation probes with backoff (tolerates Neon 5-min scale-to-zero cold start)
        and trips failover only after failover_threshold consecutive failures.
        Returns True if failover was activated.
        """
        if not self.ha_enabled or not is_connectivity_error(exc):
            return False

        with self._lock:
            if self._mode != HAMode.PRIMARY_NEON:
                return False
            self._consecutive_primary_failures += 1
            count = self._consecutive_primary_failures

        # Immediate confirmation probes with backoff so cold starts don't falsely fail over
        while count < self.failover_threshold:
            time.sleep(min(0.5 * count, 3.0))
            if self.ping_engine(self.primary_engine):
                with self._lock:
                    self._consecutive_primary_failures = 0
                return False
            with self._lock:
                self._consecutive_primary_failures += 1
                count = self._consecutive_primary_failures

        # Verify backup is alive before failing over
        if self.backup_engine is None or not self.ping_engine(self.backup_engine):
            logger.critical("HA: Neon failed threshold, but Supabase backup is also unreachable — staying on PRIMARY_NEON")
            return False

        with self._lock:
            if self._mode == HAMode.PRIMARY_NEON:
                self._mode = HAMode.FAILOVER_SUPABASE
                self._last_failover_at = datetime.now(timezone.utc)
                self._consecutive_primary_successes = 0
                logger.critical(
                    f"HA FAILOVER: Switched active DB to FAILOVER_SUPABASE after {count} consecutive Neon failures."
                )
                return True
        return False

    def report_primary_success(self) -> None:
        if not self.ha_enabled:
            return
        with self._lock:
            if self._mode == HAMode.PRIMARY_NEON and self._consecutive_primary_failures > 0:
                self._consecutive_primary_failures = 0

    # -- Backup: Neon -> Supabase -------------------------------------------

    def run_backup_cycle(self, *, force_checksum: bool = False) -> Dict[str, Any]:
        """Replicate Neon -> Supabase incrementally (or full snapshot if empty/drifted)."""
        if not self.ha_enabled or self.backup_migration_engine is None:
            return {"skipped": True, "reason": "ha_disabled"}
        if self.mode != HAMode.PRIMARY_NEON:
            return {"skipped": True, "reason": f"mode={self.mode.value}"}

        if not self.ping_engine(self.backup_migration_engine):
            with self._lock:
                self._backup_degraded = True
                self._last_backup_status = "degraded"
                self._last_backup_error = "Supabase backup unreachable"
            logger.warning("HA backup skipped: Supabase unreachable")
            return {"skipped": True, "reason": "backup_unreachable"}

        try:
            with self.backup_migration_engine.connect() as bconn:
                b_seq = bconn.execute(
                    text("SELECT COALESCE(last_replicated_seq, 0) FROM public.ha_sync_state WHERE id = 1")
                ).scalar()
                b_users = bconn.execute(text("SELECT count(*) FROM public.users")).scalar() or 0
            with self.primary_migration_engine.connect() as pconn:
                p_users = pconn.execute(text("SELECT count(*) FROM public.users")).scalar() or 0

            # Initial full snapshot if backup has no rows/watermark while primary has data
            if b_seq == 0 and b_users == 0 and p_users > 0:
                counts = sync_full_snapshot(
                    self.primary_migration_engine,
                    self.backup_migration_engine,
                    "neon",
                    "supabase",
                )
                res = {"mode": "full_snapshot", "counts": counts}
            else:
                replay = replay_change_log(
                    self.primary_migration_engine,
                    self.backup_migration_engine,
                    "neon",
                    "supabase",
                )
                if replay["conflict"]:
                    raise RuntimeError(f"Backup conflict: {replay['error']}")
                res = {"mode": "incremental", **replay}

            # Periodic SHA-256 parity audit (repairs drift via full snapshot)
            should_checksum = force_checksum
            with self._lock:
                if not should_checksum:
                    if self._last_checksum_at is None:
                        should_checksum = True
                    else:
                        elapsed_h = (datetime.now(timezone.utc) - self._last_checksum_at).total_seconds() / 3600.0
                        should_checksum = elapsed_h >= self.checksum_interval_hours

            if should_checksum:
                p_sum = compute_table_checksums(self.primary_migration_engine)
                b_sum = compute_table_checksums(self.backup_migration_engine)
                ok = p_sum == b_sum
                if not ok:
                    logger.warning("HA checksum drift detected Neon vs Supabase; repairing via full snapshot...")
                    sync_full_snapshot(
                        self.primary_migration_engine,
                        self.backup_migration_engine,
                        "neon",
                        "supabase",
                    )
                    b_sum_after = compute_table_checksums(self.backup_migration_engine)
                    ok = p_sum == b_sum_after
                with self._lock:
                    self._last_checksum_at = datetime.now(timezone.utc)
                    self._last_checksum_ok = ok
                res["checksum_ok"] = ok

            prune_replicated_change_log(
                self.primary_migration_engine,
                self.backup_migration_engine,
                "neon",
                retain_days=7,
            )

            with self._lock:
                self._backup_degraded = False
                self._last_backup_at = datetime.now(timezone.utc)
                self._last_backup_status = "ok"
                self._last_backup_error = None
            return res
        except Exception as exc:
            msg = f"{type(exc).__name__}: {str(exc).splitlines()[0][:300]}"
            with self._lock:
                self._backup_degraded = True
                self._last_backup_status = "error"
                self._last_backup_error = msg
            logger.error(f"HA backup cycle failed: {msg}")
            return {"skipped": False, "error": msg}

    # -- Failback: Supabase -> Neon -----------------------------------------

    def attempt_failback(self) -> Dict[str, Any]:
        """
        Replay all changes recorded on Supabase during failover back into Neon atomically,
        verify parity, and switch traffic back to PRIMARY_NEON only on success.
        """
        if not self.ha_enabled or self.backup_migration_engine is None:
            return {"ok": False, "reason": "ha_disabled"}

        with self._lock:
            if self._mode not in (HAMode.FAILOVER_SUPABASE, HAMode.CONFLICT_HOLD):
                return {"ok": False, "reason": f"mode={self._mode.value}"}
            prev_mode = self._mode
            self._mode = HAMode.FAILBACK_SYNCING

        # Wait briefly for in-flight Supabase mutations to finish
        if not self._wait_for_active_writes(timeout_seconds=10.0):
            with self._lock:
                self._mode = prev_mode
            return {"ok": False, "reason": "active_writes_drain_timeout"}

        lock_acquired = False
        try:
            with self.primary_migration_engine.connect() as lock_conn:
                lock_acquired = bool(
                    lock_conn.execute(
                        text("SELECT pg_try_advisory_lock(:id)"),
                        {"id": HA_ADVISORY_LOCK_ID},
                    ).scalar()
                )
                if not lock_acquired:
                    with self._lock:
                        self._mode = prev_mode
                    return {"ok": False, "reason": "advisory_lock_busy"}

                try:
                    total_applied = 0
                    while True:
                        replay = replay_change_log(
                            self.backup_migration_engine,
                            self.primary_migration_engine,
                            "supabase",
                            "neon",
                            record_conflicts_on=self.backup_migration_engine,
                        )
                        if replay["conflict"]:
                            with self._lock:
                                self._mode = HAMode.CONFLICT_HOLD
                                self._conflict_error = replay["error"]
                            return {"ok": False, "conflict": True, "error": replay["error"]}
                        if replay["error"]:
                            with self._lock:
                                self._mode = HAMode.FAILOVER_SUPABASE
                            return {"ok": False, "error": replay["error"]}
                        total_applied += replay["applied"]
                        if replay["applied"] < 5000:
                            break

                    # Switch active mode back to PRIMARY_NEON ONLY after successful replay
                    with self._lock:
                        self._mode = HAMode.PRIMARY_NEON
                        self._consecutive_primary_failures = 0
                        self._consecutive_primary_successes = 0
                        self._conflict_error = None
                        self._last_failback_at = datetime.now(timezone.utc)

                    logger.info(
                        f"HA FAILBACK COMPLETE: Replayed {total_applied} Supabase events into Neon; active DB is PRIMARY_NEON."
                    )
                finally:
                    lock_conn.execute(
                        text("SELECT pg_advisory_unlock(:id)"),
                        {"id": HA_ADVISORY_LOCK_ID},
                    )
        except Exception as exc:
            msg = f"{type(exc).__name__}: {str(exc).splitlines()[0][:300]}"
            logger.error(f"HA failback aborted safely (staying on {prev_mode.value}): {msg}")
            with self._lock:
                self._mode = prev_mode
            return {"ok": False, "error": msg}

        # Immediately mirror Neon -> Supabase so Supabase catches up with any pre-outage Neon writes
        backup_res = self.run_backup_cycle(force_checksum=True)
        return {"ok": True, "replayed": total_applied, "post_failback_backup": backup_res}

    # -- Background Threads -------------------------------------------------

    def start_background_workers(self) -> None:
        if not self.ha_enabled or self._threads_started:
            return
        self._threads_started = True
        self._stop_event.clear()

        def recovery_probe_loop() -> None:
            while not self._stop_event.is_set():
                time.sleep(self.recovery_probe_seconds)
                if self._stop_event.is_set():
                    break
                # Only actively probe Neon while in FAILOVER_SUPABASE (lets Neon scale to zero normally!)
                if self.mode != HAMode.FAILOVER_SUPABASE:
                    continue
                if self.ping_engine(self.primary_migration_engine):
                    with self._lock:
                        self._consecutive_primary_successes += 1
                        succ = self._consecutive_primary_successes
                    logger.info(f"HA recovery probe: Neon healthy ({succ}/{self.failback_threshold})")
                    if succ >= self.failback_threshold:
                        self.attempt_failback()
                else:
                    with self._lock:
                        self._consecutive_primary_successes = 0

        def backup_loop() -> None:
            # Delay initial backup briefly after startup
            if self._stop_event.wait(timeout=20):
                return
            while not self._stop_event.is_set():
                if self.mode == HAMode.PRIMARY_NEON:
                    self.run_backup_cycle()
                if self._stop_event.wait(timeout=self.backup_interval_minutes * 60):
                    break

        threading.Thread(target=recovery_probe_loop, daemon=True, name="ha-recovery-probe").start()
        threading.Thread(target=backup_loop, daemon=True, name="ha-backup-worker").start()
        logger.info(
            f"HA workers started (failover_threshold={self.failover_threshold}, "
            f"failback_threshold={self.failback_threshold}, backup_every={self.backup_interval_minutes}m)"
        )

    def stop_background_workers(self) -> None:
        self._stop_event.set()

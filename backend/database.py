from sqlalchemy import create_engine, event
from sqlalchemy.orm import declarative_base, sessionmaker
from config import (
    DATABASE_URL,
    DATABASE_URL_UNPOOLED,
    BACKUP_DATABASE_URL,
    BACKUP_DATABASE_URL_UNPOOLED,
    HA_ENABLED,
    HA_FAILOVER_THRESHOLD,
    HA_FAILBACK_THRESHOLD,
    HA_RECOVERY_PROBE_SECONDS,
    BACKUP_INTERVAL_MINUTES,
    CHECKSUM_INTERVAL_HOURS,
)
from db_ha import DBHACoordinator, build_pg_engine, install_ha_schema, is_connectivity_error


def _create_db_engine(url: str, *, is_migration: bool = False):
    # check_same_thread: False is needed only for SQLite to allow multiple threads
    if url.startswith("sqlite"):
        return create_engine(url, connect_args={"check_same_thread": False})
    return build_pg_engine(url, is_migration=is_migration, connect_timeout=15)


# Runtime engine (uses pooled DATABASE_URL on Neon)
engine = _create_db_engine(DATABASE_URL)

# Migration / DDL engine (uses direct DATABASE_URL_UNPOOLED on Neon)
migration_engine = (
    engine
    if DATABASE_URL.startswith("sqlite") or DATABASE_URL_UNPOOLED == DATABASE_URL
    else _create_db_engine(DATABASE_URL_UNPOOLED, is_migration=True)
)

# Optional backup / failover database (Supabase PostgreSQL)
_backup_configured = bool(
    HA_ENABLED
    and BACKUP_DATABASE_URL
    and not DATABASE_URL.startswith("sqlite")
    and BACKUP_DATABASE_URL != DATABASE_URL
)
backup_engine = _create_db_engine(BACKUP_DATABASE_URL) if _backup_configured else None
backup_migration_engine = (
    (
        backup_engine
        if BACKUP_DATABASE_URL_UNPOOLED == BACKUP_DATABASE_URL
        else _create_db_engine(BACKUP_DATABASE_URL_UNPOOLED, is_migration=True)
    )
    if _backup_configured
    else None
)

# Enable foreign key support and optimize performance for SQLite
if DATABASE_URL.startswith("sqlite"):
    @event.listens_for(engine, "connect")
    def set_sqlite_pragma(dbapi_connection, connection_record):
        cursor = dbapi_connection.cursor()
        cursor.execute("PRAGMA foreign_keys=ON")
        cursor.execute("PRAGMA journal_mode=WAL")
        cursor.execute("PRAGMA synchronous=NORMAL")
        cursor.execute("PRAGMA busy_timeout=5000")
        cursor.execute("PRAGMA cache_size=-64000")  # 64MB cache size
        cursor.close()

SessionLocal = sessionmaker(autocommit=False, autoflush=False, bind=engine)
Base = declarative_base()

ha_coordinator = DBHACoordinator(
    primary_engine=engine,
    primary_migration_engine=migration_engine,
    primary_session_factory=SessionLocal,
    backup_engine=backup_engine,
    backup_migration_engine=backup_migration_engine,
    ha_enabled=_backup_configured,
    failover_threshold=HA_FAILOVER_THRESHOLD,
    failback_threshold=HA_FAILBACK_THRESHOLD,
    recovery_probe_seconds=HA_RECOVERY_PROBE_SECONDS,
    backup_interval_minutes=BACKUP_INTERVAL_MINUTES,
    checksum_interval_hours=CHECKSUM_INTERVAL_HOURS,
)


def get_session():
    """Return a SQLAlchemy Session bound to the currently active database (Neon or failover Supabase)."""
    return ha_coordinator.create_session()


def get_db():
    db = get_session()
    try:
        yield db
        ha_coordinator.report_primary_success()
    except Exception as exc:
        if is_connectivity_error(exc):
            ha_coordinator.report_primary_error(exc)
        raise
    finally:
        db.close()


def init_ha_on_startup():
    """Initialize HA schema, triggers, and strided sequences on reachable DBs and pick boot mode."""
    if not ha_coordinator.ha_enabled:
        return ha_coordinator.mode
    from logging_config import logger

    # Initialize HA objects on Neon primary if reachable
    if ha_coordinator.ping_engine(migration_engine):
        try:
            Base.metadata.create_all(bind=migration_engine)
            run_migrations()
            install_ha_schema(migration_engine, "neon")
        except Exception as exc:
            logger.error(f"HA startup schema check warning (neon): {exc}")
    else:
        logger.warning("HA startup: Neon unreachable; skipping Neon schema init for now.")

    # Initialize HA objects on Supabase backup if reachable
    if backup_migration_engine is not None and ha_coordinator.ping_engine(backup_migration_engine):
        try:
            Base.metadata.create_all(bind=backup_migration_engine)
            install_ha_schema(backup_migration_engine, "supabase")
        except Exception as exc:
            logger.error(f"HA startup schema check warning (supabase): {exc}")
    else:
        logger.warning("HA startup: Supabase backup unreachable; running degraded on primary.")

    return ha_coordinator.select_boot_mode()

def execute_migration_statement(sql_statement):
    import time
    from logging_config import logger
    from sqlalchemy import text
    dialect = migration_engine.dialect.name
    if dialect != "postgresql":
        with migration_engine.begin() as conn:
            conn.execute(text(sql_statement))
        return

    # Retry loop to acquire lock with graceful backoff (SET LOCAL avoids leaking session state on poolers)
    for attempt in range(1, 4):
        try:
            with migration_engine.begin() as conn:
                conn.execute(text("SET LOCAL lock_timeout = '3s'"))
                conn.execute(text(sql_statement))
            return # Success!
        except Exception as e:
            err_msg = str(e).lower()
            if "lock" in err_msg or "timeout" in err_msg or "cancel" in err_msg:
                logger.warning(f"Lock timeout (attempt {attempt}/3) for: {sql_statement}. Waiting for lock release...")
                time.sleep(attempt * 1.5)
            else:
                # Real error, raise it
                raise e

    # Final attempt: execute in blocking mode to guarantee success
    logger.warning(f"All lock-retries failed for: {sql_statement}. Executing in blocking mode...")
    try:
        with migration_engine.begin() as conn:
            conn.execute(text("SET LOCAL lock_timeout = 0"))
            conn.execute(text(sql_statement))
    except Exception as final_err:
        logger.error(f"Migration statement failed in blocking mode: {sql_statement}. Error: {final_err}")
        raise final_err


def run_migrations():
    from sqlalchemy import inspect, text
    from logging_config import logger
    inspector = inspect(migration_engine)
    table_names = inspector.get_table_names()
    dialect_name = migration_engine.dialect.name
    
    # Dialect-specific types
    datetime_type = "TIMESTAMP" if dialect_name == "postgresql" else "DATETIME"
    
    # 1. Migrate families table
    if "families" in table_names:
        columns = [col["name"] for col in inspector.get_columns("families")]
        if "secret_code_sha256" not in columns:
            try:
                execute_migration_statement("ALTER TABLE families ADD COLUMN secret_code_sha256 VARCHAR(64)")
                execute_migration_statement("CREATE UNIQUE INDEX ix_families_secret_code_sha256 ON families(secret_code_sha256)")
                logger.info("Migration: Successfully added secret_code_sha256 column and index to families table.")
            except Exception as e:
                logger.error(f"Migration error (families secret_code_sha256): {str(e)}")
        if "storage_quota_bytes" not in columns:
            try:
                execute_migration_statement("ALTER TABLE families ADD COLUMN storage_quota_bytes INTEGER NOT NULL DEFAULT 524288000")
                logger.info("Migration: Successfully added storage_quota_bytes column to families table.")
            except Exception as e:
                logger.error(f"Migration error (families storage_quota_bytes): {str(e)}")

    # 2. Migrate folders table
    if "folders" in table_names:
        columns = [col["name"] for col in inspector.get_columns("folders")]
        if "deleted_at" not in columns:
            try:
                execute_migration_statement(f"ALTER TABLE folders ADD COLUMN deleted_at {datetime_type}")
                execute_migration_statement("CREATE INDEX ix_folders_deleted_at ON folders(deleted_at)")
                logger.info("Migration: Successfully added deleted_at column to folders table.")
            except Exception as e:
                logger.error(f"Migration error (folders deleted_at): {str(e)}")
        if "deletion_batch_id" not in columns:
            try:
                execute_migration_statement("ALTER TABLE folders ADD COLUMN deletion_batch_id VARCHAR(36)")
                execute_migration_statement("CREATE INDEX ix_folders_deletion_batch_id ON folders(deletion_batch_id)")
                logger.info("Migration: Successfully added deletion_batch_id column and index to folders table.")
            except Exception as e:
                logger.error(f"Migration error (folders deletion_batch_id): {str(e)}")
        if "cloud_folder_id" not in columns:
            try:
                execute_migration_statement("ALTER TABLE folders ADD COLUMN cloud_folder_id VARCHAR(255)")
                logger.info("Migration: Successfully added cloud_folder_id column to folders table.")
            except Exception as e:
                logger.error(f"Migration error (folders cloud_folder_id): {str(e)}")
        if "google_drive_folder_id" not in columns:
            try:
                execute_migration_statement("ALTER TABLE folders ADD COLUMN google_drive_folder_id VARCHAR(255)")
                logger.info("Migration: Successfully added google_drive_folder_id column to folders table.")
            except Exception as e:
                logger.error(f"Migration error (folders google_drive_folder_id): {str(e)}")
        if "account_folder_ids" not in columns:
            try:
                execute_migration_statement("ALTER TABLE folders ADD COLUMN account_folder_ids TEXT")
                logger.info("Migration: Successfully added account_folder_ids column to folders table.")
            except Exception as e:
                logger.error(f"Migration error (folders account_folder_ids): {str(e)}")
        # Data migration for folders
        with migration_engine.begin() as conn:
            try:
                conn.execute(text("UPDATE folders SET google_drive_folder_id = cloud_folder_id WHERE google_drive_folder_id IS NULL AND cloud_folder_id IS NOT NULL AND id IN (SELECT f.id FROM folders f JOIN families fam ON f.family_id = fam.id WHERE fam.storage_provider = 'google')"))
            except Exception as e:
                logger.error(f"Migration error (folders data migration): {str(e)}")

    # 3. Migrate files table
    if "files" in table_names:
        columns = [col["name"] for col in inspector.get_columns("files")]
        if "deleted_at" not in columns:
            try:
                execute_migration_statement(f"ALTER TABLE files ADD COLUMN deleted_at {datetime_type}")
                execute_migration_statement("CREATE INDEX ix_files_deleted_at ON files(deleted_at)")
                logger.info("Migration: Successfully added deleted_at column to files table.")
            except Exception as e:
                logger.error(f"Migration error (files deleted_at): {str(e)}")
        if "deletion_batch_id" not in columns:
            try:
                execute_migration_statement("ALTER TABLE files ADD COLUMN deletion_batch_id VARCHAR(36)")
                execute_migration_statement("CREATE INDEX ix_files_deletion_batch_id ON files(deletion_batch_id)")
                logger.info("Migration: Successfully added deletion_batch_id column and index to files table.")
            except Exception as e:
                logger.error(f"Migration error (files deletion_batch_id): {str(e)}")
        if "cloud_file_id" in columns and "file_id" not in columns:
            try:
                execute_migration_statement("ALTER TABLE files RENAME COLUMN cloud_file_id TO file_id")
                logger.info("Migration: Successfully renamed cloud_file_id to file_id.")
            except Exception as e:
                logger.error(f"Migration error (rename cloud_file_id): {str(e)}")
        if "pending_sync" not in columns:
            try:
                execute_migration_statement("ALTER TABLE files ADD COLUMN pending_sync INTEGER NOT NULL DEFAULT 1")
                execute_migration_statement("CREATE INDEX ix_files_pending_sync ON files(pending_sync)")
                logger.info("Migration: Successfully added pending_sync column to files table.")
            except Exception as e:
                logger.error(f"Migration error (files pending_sync): {str(e)}")
        if "pending_sync_at" not in columns:
            try:
                execute_migration_statement(f"ALTER TABLE files ADD COLUMN pending_sync_at {datetime_type}")
                logger.info("Migration: Successfully added pending_sync_at column to files table.")
            except Exception as e:
                logger.error(f"Migration error (files pending_sync_at): {str(e)}")
        if "synced_to" not in columns:
            try:
                execute_migration_statement("ALTER TABLE files ADD COLUMN synced_to VARCHAR(50)")
                logger.info("Migration: Successfully added synced_to column to files table.")
            except Exception as e:
                logger.error(f"Migration error (files synced_to): {str(e)}")
        if "storage_provider" not in columns:
            try:
                execute_migration_statement("ALTER TABLE files ADD COLUMN storage_provider VARCHAR(50) NOT NULL DEFAULT 'local'")
                logger.info("Migration: Successfully added storage_provider column to files table.")
            except Exception as e:
                logger.error(f"Migration error (files storage_provider): {str(e)}")

        if "lock_acquired_at" not in columns:
            try:
                execute_migration_statement(f"ALTER TABLE files ADD COLUMN lock_acquired_at {datetime_type}")
                execute_migration_statement("CREATE INDEX ix_files_lock_acquired_at ON files(lock_acquired_at)")
                logger.info("Migration: Successfully added lock_acquired_at column and index to files table.")
            except Exception as e:
                logger.error(f"Migration error (files lock_acquired_at): {str(e)}")

        if "lock_holder" not in columns:
            try:
                execute_migration_statement("ALTER TABLE files ADD COLUMN lock_holder VARCHAR(255)")
                execute_migration_statement("CREATE INDEX ix_files_lock_holder ON files(lock_holder)")
                logger.info("Migration: Successfully added lock_holder column and index to files table.")
            except Exception as e:
                logger.error(f"Migration error (files lock_holder): {str(e)}")

        if "sync_retry_count" not in columns:
            try:
                execute_migration_statement("ALTER TABLE files ADD COLUMN sync_retry_count INTEGER NOT NULL DEFAULT 0")
                logger.info("Migration: Successfully added sync_retry_count column to files table.")
            except Exception as e:
                logger.error(f"Migration error (files sync_retry_count): {str(e)}")

        # Add local_file_id and cloud_file_id columns
        if "local_file_id" not in columns:
            try:
                execute_migration_statement("ALTER TABLE files ADD COLUMN local_file_id VARCHAR(255)")
                logger.info("Migration: Successfully added local_file_id column to files table.")
            except Exception as e:
                logger.error(f"Migration error (files local_file_id): {str(e)}")
        
        if "cloud_file_id" not in columns:
            try:
                execute_migration_statement("ALTER TABLE files ADD COLUMN cloud_file_id VARCHAR(255)")
                logger.info("Migration: Successfully added cloud_file_id column to files table.")
            except Exception as e:
                logger.error(f"Migration error (files cloud_file_id): {str(e)}")

        if "google_drive_file_id" not in columns:
            try:
                execute_migration_statement("ALTER TABLE files ADD COLUMN google_drive_file_id VARCHAR(255)")
                logger.info("Migration: Successfully added google_drive_file_id column to files table.")
            except Exception as e:
                logger.error(f"Migration error (files google_drive_file_id): {str(e)}")

        if "primary_storage" not in columns:
            try:
                execute_migration_statement("ALTER TABLE files ADD COLUMN primary_storage VARCHAR(50)")
                logger.info("Migration: Successfully added primary_storage column to files table.")
            except Exception as e:
                logger.error(f"Migration error (files primary_storage): {str(e)}")

        if "backup_status" not in columns:
            try:
                execute_migration_statement("ALTER TABLE files ADD COLUMN backup_status VARCHAR(50)")
                logger.info("Migration: Successfully added backup_status column to files table.")
            except Exception as e:
                logger.error(f"Migration error (files backup_status): {str(e)}")

        # Run data migration to populate local_file_id and cloud_file_id
        with migration_engine.begin() as conn:
            try:
                # Migrate local files
                conn.execute(text("UPDATE files SET local_file_id = file_id WHERE (storage_provider = 'local' OR storage_provider IS NULL) AND local_file_id IS NULL"))
                # Migrate cloud files
                conn.execute(text("UPDATE files SET cloud_file_id = file_id WHERE storage_provider IS NOT NULL AND storage_provider != 'local' AND cloud_file_id IS NULL"))
                logger.info("Migration: Successfully completed data migration for files.local_file_id and files.cloud_file_id.")
            except Exception as e:
                logger.error(f"Migration error during files column data migration: {str(e)}")

        # Dual-storage specific data migration
        with migration_engine.begin() as conn:
            try:
                conn.execute(text("UPDATE files SET google_drive_file_id = cloud_file_id WHERE google_drive_file_id IS NULL AND storage_provider = 'google' AND cloud_file_id IS NOT NULL"))
            except Exception as e:
                logger.error(f"Migration error during dual-storage specific data migration: {str(e)}")

        # Add index on pending_sync_at to optimize order_by queries
        try:
            execute_migration_statement("CREATE INDEX ix_files_pending_sync_at ON files(pending_sync_at)")
            logger.info("Migration: Successfully created index ix_files_pending_sync_at.")
        except Exception:
            pass

        if "storage_account_id" not in columns:
            try:
                execute_migration_statement("ALTER TABLE files ADD COLUMN storage_account_id INTEGER REFERENCES storage_accounts(id)")
                execute_migration_statement("CREATE INDEX ix_files_storage_account_id ON files(storage_account_id)")
                logger.info("Migration: Successfully added storage_account_id column to files table.")
            except Exception as e:
                logger.error(f"Migration error (files storage_account_id): {str(e)}")

    # Migrate users table
    if "users" in table_names:
        columns = [col["name"] for col in inspector.get_columns("users")]
        if "current_token_jti" not in columns:
            try:
                execute_migration_statement("ALTER TABLE users ADD COLUMN current_token_jti VARCHAR(64)")
                logger.info("Migration: Successfully added current_token_jti column to users table.")
            except Exception as e:
                logger.error(f"Migration error (users current_token_jti): {str(e)}")

        if "mobile_token_jti" not in columns:
            try:
                execute_migration_statement("ALTER TABLE users ADD COLUMN mobile_token_jti VARCHAR(64)")
                logger.info("Migration: Successfully added mobile_token_jti column to users table.")
            except Exception as e:
                logger.error(f"Migration error (users mobile_token_jti): {str(e)}")

        if "google_id" not in columns:
            try:
                execute_migration_statement("ALTER TABLE users ADD COLUMN google_id VARCHAR(255)")
                execute_migration_statement("CREATE UNIQUE INDEX ix_users_google_id ON users(google_id)")
                logger.info("Migration: Successfully added google_id column and unique index to users table.")
            except Exception as e:
                logger.error(f"Migration error (users google_id): {str(e)}")

    # 4. Migrate audit_logs table
    if "audit_logs" in table_names:
        columns = [col["name"] for col in inspector.get_columns("audit_logs")]
        if "family_id" not in columns:
            try:
                execute_migration_statement("ALTER TABLE audit_logs ADD COLUMN family_id VARCHAR(36)")
                logger.info("Migration: Successfully added family_id column to audit_logs table.")
            except Exception as e:
                logger.error(f"Migration error (audit_logs family_id): {str(e)}")
        
        try:
            execute_migration_statement("CREATE INDEX ix_audit_logs_family_id ON audit_logs(family_id)")
        except Exception:
            pass
        try:
            execute_migration_statement("CREATE INDEX ix_audit_logs_family_timestamp ON audit_logs(family_id, timestamp)")
        except Exception:
            pass

    # 5. Add performance indexes for cloud file/folder ID lookups
    performance_indexes = [
        ("files", "ix_files_cloud_file_id", "CREATE INDEX ix_files_cloud_file_id ON files(cloud_file_id)"),
        ("files", "ix_files_google_drive_file_id", "CREATE INDEX ix_files_google_drive_file_id ON files(google_drive_file_id)"),
        ("files", "ix_files_local_file_id", "CREATE INDEX ix_files_local_file_id ON files(local_file_id)"),
        ("files", "ix_files_pending_sync_retry", "CREATE INDEX ix_files_pending_sync_retry ON files(pending_sync, sync_retry_count)"),
        ("folders", "ix_folders_cloud_folder_id", "CREATE INDEX ix_folders_cloud_folder_id ON folders(cloud_folder_id)"),
        ("folders", "ix_folders_google_drive_folder_id", "CREATE INDEX ix_folders_google_drive_folder_id ON folders(google_drive_folder_id)"),
    ]
    for table_name, index_name, sql in performance_indexes:
        if table_name in table_names:
            try:
                execute_migration_statement(sql)
                logger.info(f"Migration: Successfully created index {index_name}.")
            except Exception:
                pass  # Index likely already exists

    # 6. Migrate storage_accounts table
    if "storage_accounts" in table_names:
        columns = [col["name"] for col in inspector.get_columns("storage_accounts")]
        if "user_id" not in columns:
            try:
                execute_migration_statement("ALTER TABLE storage_accounts ADD COLUMN user_id INTEGER")
                execute_migration_statement("CREATE INDEX ix_storage_accounts_user_id ON storage_accounts(user_id)")
                logger.info("Migration: Successfully added user_id column to storage_accounts table.")
            except Exception as e:
                logger.error(f"Migration error (storage_accounts user_id): {str(e)}")

    # 7. Convert integer byte/quota columns to BIGINT in PostgreSQL to avoid numeric overflow
    if dialect_name == "postgresql":
        bigint_migrations = [
            ("storage_accounts", "ALTER TABLE storage_accounts ALTER COLUMN cached_quota_total TYPE BIGINT"),
            ("storage_accounts", "ALTER TABLE storage_accounts ALTER COLUMN cached_quota_used TYPE BIGINT"),
            ("families", "ALTER TABLE families ALTER COLUMN storage_quota_bytes TYPE BIGINT"),
            ("files", "ALTER TABLE files ALTER COLUMN size_bytes TYPE BIGINT"),
        ]
        for tbl, sql in bigint_migrations:
            if tbl in table_names:
                try:
                    execute_migration_statement(sql)
                    logger.info(f"Migration: Ensured BIGINT on {tbl} ({sql})")
                except Exception as e:
                    logger.warning(f"BIGINT migration note for {tbl}: {e}")

    # 8. One-time auto-backfill of existing single Google account into storage_accounts table
    if "families" in table_names and "storage_accounts" in table_names:
        try:
            from models import Family, StorageAccount, File
            db_session = SessionLocal()
            try:
                families = db_session.query(Family).all()
                for family in families:
                    if family.storage_provider == "google" and family.storage_config:
                        cfg = family.storage_config
                        g_cfg = cfg.get("google", cfg) if isinstance(cfg, dict) else {}
                        if g_cfg.get("client_id") and g_cfg.get("refresh_token"):
                            existing_acct = db_session.query(StorageAccount).filter(
                                StorageAccount.family_id == family.id,
                                StorageAccount.provider == "google"
                            ).first()
                            if not existing_acct:
                                acct = StorageAccount(
                                    family_id=family.id,
                                    provider="google",
                                    email=g_cfg.get("email") or f"{family.name} (Google)",
                                    vault_folder_id=cfg.get("google_vault_folder_id") or family.vault_folder_id,
                                    status="active",
                                    priority=0
                                )
                                acct.config = g_cfg
                                db_session.add(acct)
                                db_session.flush()
                                
                                # Backfill files belonging to this family
                                db_session.query(File).filter(
                                    File.family_id == family.id,
                                    File.storage_provider == "google",
                                    File.storage_account_id == None
                                ).update({"storage_account_id": acct.id}, synchronize_session=False)
                                db_session.commit()
                                logger.info(f"Migration: Backfilled StorageAccount for family {family.id} (account_id={acct.id})")
            finally:
                db_session.close()
        except Exception as e:
            logger.error(f"Migration error (storage_accounts backfill): {str(e)}")

    # 9. Clean up any legacy orphaned member users (users with role='member' that have no family memberships)
    if "users" in table_names and "family_members" in table_names:
        try:
            from models import User
            db_session = SessionLocal()
            try:
                orphaned_users = db_session.query(User).filter(
                    User.role == "member"
                ).all()
                for u in orphaned_users:
                    if not u.family_memberships and not u.families_administered:
                        logger.info(f"Cleanup: Removing orphaned member user '{u.username}' (ID: {u.id}, email: {u.email})")
                        db_session.delete(u)
                db_session.commit()
            finally:
                db_session.close()
        except Exception as e:
            logger.warning(f"Note on orphaned member cleanup: {str(e)}")

    # 10. Ensure password_reset_otps has otp_code_hash column
    if "password_reset_otps" in table_names:
        try:
            otp_columns = [col["name"] for col in inspector.get_columns("password_reset_otps")]
            if "otp_code_hash" not in otp_columns:
                logger.info("Migration: Adding otp_code_hash column to password_reset_otps")
                execute_migration_statement("ALTER TABLE password_reset_otps ADD COLUMN otp_code_hash VARCHAR(64)")
        except Exception as e:
            logger.warning(f"Note on otp_code_hash migration: {str(e)}")



use super::DbPool;

/// Idempotent schema initialization creating all 10 tables and indexes
/// matching `backend/models.py` + `backend/database.py` (never drops data).
pub async fn init_schema(pool: &DbPool) -> Result<(), sqlx::Error> {
    match pool {
        DbPool::Sqlite(p) => init_sqlite(p).await,
        DbPool::Postgres(p) => init_postgres(p).await,
    }
}

async fn init_sqlite(pool: &sqlx::SqlitePool) -> Result<(), sqlx::Error> {
    let stmts = [
        "CREATE TABLE IF NOT EXISTS users (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            username VARCHAR(50) NOT NULL UNIQUE,
            email VARCHAR(255) NOT NULL UNIQUE,
            password_hash VARCHAR(255),
            role VARCHAR(50) DEFAULT 'member',
            google_id VARCHAR(255) UNIQUE,
            created_at DATETIME DEFAULT CURRENT_TIMESTAMP,
            current_token_jti VARCHAR(64),
            mobile_token_jti VARCHAR(64)
        )",
        "CREATE TABLE IF NOT EXISTS families (
            id VARCHAR(36) PRIMARY KEY,
            name VARCHAR(255) NOT NULL,
            admin_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
            secret_code_hash VARCHAR(255) NOT NULL,
            secret_code_sha256 VARCHAR(64) UNIQUE,
            max_members INTEGER NOT NULL DEFAULT 10,
            created_at DATETIME DEFAULT CURRENT_TIMESTAMP,
            expires_at DATETIME,
            storage_provider VARCHAR(50),
            storage_config VARCHAR(2048),
            vault_folder_id VARCHAR(255),
            storage_quota_bytes INTEGER NOT NULL DEFAULT 524288000
        )",
        "CREATE TABLE IF NOT EXISTS family_members (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            family_id VARCHAR(36) NOT NULL REFERENCES families(id) ON DELETE CASCADE,
            user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
            role VARCHAR(50) DEFAULT 'member',
            joined_at DATETIME DEFAULT CURRENT_TIMESTAMP,
            UNIQUE(family_id, user_id)
        )",
        "CREATE TABLE IF NOT EXISTS storage_accounts (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            family_id VARCHAR(36) NOT NULL REFERENCES families(id) ON DELETE CASCADE,
            provider VARCHAR(50) NOT NULL,
            external_account_id VARCHAR(255),
            email VARCHAR(255),
            label VARCHAR(100),
            vault_folder_id VARCHAR(255),
            config VARCHAR(4096),
            status VARCHAR(20) NOT NULL DEFAULT 'active',
            priority INTEGER NOT NULL DEFAULT 0,
            cached_quota_total INTEGER,
            cached_quota_used INTEGER,
            quota_checked_at DATETIME,
            user_id INTEGER REFERENCES users(id) ON DELETE SET NULL,
            created_at DATETIME DEFAULT CURRENT_TIMESTAMP,
            disconnected_at DATETIME,
            UNIQUE(family_id, provider, external_account_id)
        )",
        "CREATE TABLE IF NOT EXISTS folders (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            name VARCHAR(255) NOT NULL,
            parent_id INTEGER REFERENCES folders(id) ON DELETE CASCADE,
            family_id VARCHAR(36) NOT NULL REFERENCES families(id) ON DELETE CASCADE,
            created_at DATETIME DEFAULT CURRENT_TIMESTAMP,
            deleted_at DATETIME,
            deletion_batch_id VARCHAR(36),
            cloud_folder_id VARCHAR(255),
            google_drive_folder_id VARCHAR(255),
            account_folder_ids TEXT
        )",
        "CREATE TABLE IF NOT EXISTS files (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            filename VARCHAR(255) NOT NULL,
            file_type VARCHAR(100) NOT NULL,
            size_bytes INTEGER NOT NULL,
            uploader_id INTEGER REFERENCES users(id) ON DELETE SET NULL,
            folder_id INTEGER REFERENCES folders(id) ON DELETE CASCADE,
            family_id VARCHAR(36) NOT NULL REFERENCES families(id) ON DELETE CASCADE,
            upload_date DATETIME DEFAULT CURRENT_TIMESTAMP,
            deleted_at DATETIME,
            deletion_batch_id VARCHAR(36),
            storage_provider VARCHAR(50) NOT NULL DEFAULT 'local',
            file_id VARCHAR(255),
            local_file_id VARCHAR(255),
            cloud_file_id VARCHAR(255),
            google_drive_file_id VARCHAR(255),
            primary_storage VARCHAR(50),
            backup_status VARCHAR(50),
            cloud_link VARCHAR(1024),
            pending_sync BOOLEAN NOT NULL DEFAULT 1,
            pending_sync_at DATETIME,
            synced_to VARCHAR(50),
            lock_acquired_at DATETIME,
            lock_holder VARCHAR(255),
            sync_retry_count INTEGER NOT NULL DEFAULT 0,
            storage_account_id INTEGER REFERENCES storage_accounts(id) ON DELETE SET NULL
        )",
        "CREATE TABLE IF NOT EXISTS audit_logs (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            action VARCHAR(50) NOT NULL,
            timestamp DATETIME DEFAULT CURRENT_TIMESTAMP,
            user_id INTEGER REFERENCES users(id) ON DELETE SET NULL,
            family_id VARCHAR(36) REFERENCES families(id) ON DELETE CASCADE,
            ip_address VARCHAR(45),
            details VARCHAR(1024)
        )",
        "CREATE TABLE IF NOT EXISTS shared_links (
            id VARCHAR(32) PRIMARY KEY,
            file_id INTEGER NOT NULL REFERENCES files(id) ON DELETE CASCADE,
            family_id VARCHAR(36) NOT NULL REFERENCES families(id) ON DELETE CASCADE,
            password_hash VARCHAR(255),
            expires_at DATETIME,
            max_downloads INTEGER,
            download_count INTEGER NOT NULL DEFAULT 0,
            created_at DATETIME DEFAULT CURRENT_TIMESTAMP,
            created_by INTEGER REFERENCES users(id) ON DELETE SET NULL
        )",
        "CREATE TABLE IF NOT EXISTS revoked_tokens (
            jti VARCHAR(64) PRIMARY KEY,
            revoked_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP
        )",
        "CREATE TABLE IF NOT EXISTS user_sessions (
            session_id VARCHAR(64) PRIMARY KEY,
            user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
            client_type VARCHAR(20) NOT NULL DEFAULT 'web',
            token_jti VARCHAR(64),
            user_agent VARCHAR(255),
            active_family_id VARCHAR(36) REFERENCES families(id) ON DELETE SET NULL,
            created_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
            last_seen_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
            revoked_at DATETIME
        )",
        "CREATE TABLE IF NOT EXISTS password_reset_otps (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            email VARCHAR(255) NOT NULL,
            otp_code VARCHAR(6),
            otp_code_hash VARCHAR(64),
            expires_at DATETIME NOT NULL,
            created_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
            is_used BOOLEAN NOT NULL DEFAULT 0
        )",
        "CREATE TABLE IF NOT EXISTS family_join_otps (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            email VARCHAR(255) NOT NULL,
            family_id VARCHAR(36) NOT NULL REFERENCES families(id) ON DELETE CASCADE,
            requested_username VARCHAR(50),
            otp_code_hash VARCHAR(64) NOT NULL,
            expires_at DATETIME NOT NULL,
            created_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
            is_used BOOLEAN NOT NULL DEFAULT 0
        )",
        "CREATE INDEX IF NOT EXISTS ix_folders_family_parent_deleted ON folders(family_id, parent_id, deleted_at)",
        "CREATE INDEX IF NOT EXISTS ix_folders_cloud_folder_id ON folders(cloud_folder_id)",
        "CREATE INDEX IF NOT EXISTS ix_folders_google_drive_folder_id ON folders(google_drive_folder_id)",
        "CREATE INDEX IF NOT EXISTS ix_folders_deleted_at ON folders(deleted_at)",
        "CREATE INDEX IF NOT EXISTS ix_folders_deletion_batch_id ON folders(deletion_batch_id)",
        "CREATE INDEX IF NOT EXISTS ix_files_family_folder_deleted ON files(family_id, folder_id, deleted_at)",
        "CREATE INDEX IF NOT EXISTS ix_files_family_deleted ON files(family_id, deleted_at)",
        "CREATE INDEX IF NOT EXISTS ix_files_cloud_file_id ON files(cloud_file_id)",
        "CREATE INDEX IF NOT EXISTS ix_files_google_drive_file_id ON files(google_drive_file_id)",
        "CREATE INDEX IF NOT EXISTS ix_files_local_file_id ON files(local_file_id)",
        "CREATE INDEX IF NOT EXISTS ix_files_pending_sync_retry ON files(pending_sync, sync_retry_count)",
        "CREATE INDEX IF NOT EXISTS ix_files_pending_sync_at ON files(pending_sync_at)",
        "CREATE INDEX IF NOT EXISTS ix_files_lock_acquired_at ON files(lock_acquired_at)",
        "CREATE INDEX IF NOT EXISTS ix_files_lock_holder ON files(lock_holder)",
        "CREATE INDEX IF NOT EXISTS ix_files_storage_account_id ON files(storage_account_id)",
        "CREATE INDEX IF NOT EXISTS ix_audit_logs_family_timestamp ON audit_logs(family_id, timestamp)",
        "CREATE INDEX IF NOT EXISTS ix_storage_accounts_user_id ON storage_accounts(user_id)",
        "CREATE INDEX IF NOT EXISTS ix_password_reset_otps_email ON password_reset_otps(email)",
        "CREATE INDEX IF NOT EXISTS ix_password_reset_otps_hash ON password_reset_otps(otp_code_hash)",
        "CREATE INDEX IF NOT EXISTS ix_family_join_otps_lookup ON family_join_otps(email, family_id, is_used)",
        "CREATE INDEX IF NOT EXISTS ix_user_sessions_user_revoked ON user_sessions(user_id, revoked_at)",
    ];

    // Run all idempotent DDL statements in a single simple-protocol round-trip (~1s vs ~30s on Neon)
    let batch_sql = stmts.join(";\n");
    sqlx::raw_sql(&batch_sql).execute(pool).await?;

    // Backfill active_family_id on pre-existing SQLite databases
    let cols: Vec<(i64, String)> = sqlx::query_as("SELECT cid, name FROM pragma_table_info('user_sessions')")
        .fetch_all(pool)
        .await?;
    if !cols.iter().any(|(_, name)| name == "active_family_id") {
        sqlx::query("ALTER TABLE user_sessions ADD COLUMN active_family_id VARCHAR(36)")
            .execute(pool)
            .await?;
    }
    Ok(())
}

async fn init_postgres(pool: &sqlx::PgPool) -> Result<(), sqlx::Error> {
    let stmts = [
        "CREATE TABLE IF NOT EXISTS users (
            id SERIAL PRIMARY KEY,
            username VARCHAR(50) NOT NULL UNIQUE,
            email VARCHAR(255) NOT NULL UNIQUE,
            password_hash VARCHAR(255),
            role VARCHAR(50) DEFAULT 'member',
            google_id VARCHAR(255) UNIQUE,
            created_at TIMESTAMPTZ DEFAULT now(),
            current_token_jti VARCHAR(64),
            mobile_token_jti VARCHAR(64)
        )",
        "CREATE TABLE IF NOT EXISTS families (
            id VARCHAR(36) PRIMARY KEY,
            name VARCHAR(255) NOT NULL,
            admin_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
            secret_code_hash VARCHAR(255) NOT NULL,
            secret_code_sha256 VARCHAR(64) UNIQUE,
            max_members INTEGER NOT NULL DEFAULT 10,
            created_at TIMESTAMPTZ DEFAULT now(),
            expires_at TIMESTAMPTZ,
            storage_provider VARCHAR(50),
            storage_config VARCHAR(2048),
            vault_folder_id VARCHAR(255),
            storage_quota_bytes BIGINT NOT NULL DEFAULT 524288000
        )",
        "CREATE TABLE IF NOT EXISTS family_members (
            id SERIAL PRIMARY KEY,
            family_id VARCHAR(36) NOT NULL REFERENCES families(id) ON DELETE CASCADE,
            user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
            role VARCHAR(50) DEFAULT 'member',
            joined_at TIMESTAMPTZ DEFAULT now(),
            UNIQUE(family_id, user_id)
        )",
        "CREATE TABLE IF NOT EXISTS storage_accounts (
            id SERIAL PRIMARY KEY,
            family_id VARCHAR(36) NOT NULL REFERENCES families(id) ON DELETE CASCADE,
            provider VARCHAR(50) NOT NULL,
            external_account_id VARCHAR(255),
            email VARCHAR(255),
            label VARCHAR(100),
            vault_folder_id VARCHAR(255),
            config VARCHAR(4096),
            status VARCHAR(20) NOT NULL DEFAULT 'active',
            priority INTEGER NOT NULL DEFAULT 0,
            cached_quota_total BIGINT,
            cached_quota_used BIGINT,
            quota_checked_at TIMESTAMPTZ,
            user_id INTEGER REFERENCES users(id) ON DELETE SET NULL,
            created_at TIMESTAMPTZ DEFAULT now(),
            disconnected_at TIMESTAMPTZ,
            UNIQUE(family_id, provider, external_account_id)
        )",
        "CREATE TABLE IF NOT EXISTS folders (
            id SERIAL PRIMARY KEY,
            name VARCHAR(255) NOT NULL,
            parent_id INTEGER REFERENCES folders(id) ON DELETE CASCADE,
            family_id VARCHAR(36) NOT NULL REFERENCES families(id) ON DELETE CASCADE,
            created_at TIMESTAMPTZ DEFAULT now(),
            deleted_at TIMESTAMPTZ,
            deletion_batch_id VARCHAR(36),
            cloud_folder_id VARCHAR(255),
            google_drive_folder_id VARCHAR(255),
            account_folder_ids TEXT
        )",
        "CREATE TABLE IF NOT EXISTS files (
            id SERIAL PRIMARY KEY,
            filename VARCHAR(255) NOT NULL,
            file_type VARCHAR(100) NOT NULL,
            size_bytes BIGINT NOT NULL,
            uploader_id INTEGER REFERENCES users(id) ON DELETE SET NULL,
            folder_id INTEGER REFERENCES folders(id) ON DELETE CASCADE,
            family_id VARCHAR(36) NOT NULL REFERENCES families(id) ON DELETE CASCADE,
            upload_date TIMESTAMPTZ DEFAULT now(),
            deleted_at TIMESTAMPTZ,
            deletion_batch_id VARCHAR(36),
            storage_provider VARCHAR(50) NOT NULL DEFAULT 'local',
            file_id VARCHAR(255),
            local_file_id VARCHAR(255),
            cloud_file_id VARCHAR(255),
            google_drive_file_id VARCHAR(255),
            primary_storage VARCHAR(50),
            backup_status VARCHAR(50),
            cloud_link VARCHAR(1024),
            pending_sync BOOLEAN NOT NULL DEFAULT true,
            pending_sync_at TIMESTAMPTZ,
            synced_to VARCHAR(50),
            lock_acquired_at TIMESTAMPTZ,
            lock_holder VARCHAR(255),
            sync_retry_count INTEGER NOT NULL DEFAULT 0,
            storage_account_id INTEGER REFERENCES storage_accounts(id) ON DELETE SET NULL
        )",
        "CREATE TABLE IF NOT EXISTS audit_logs (
            id SERIAL PRIMARY KEY,
            action VARCHAR(50) NOT NULL,
            timestamp TIMESTAMPTZ DEFAULT now(),
            user_id INTEGER REFERENCES users(id) ON DELETE SET NULL,
            family_id VARCHAR(36) REFERENCES families(id) ON DELETE CASCADE,
            ip_address VARCHAR(45),
            details VARCHAR(1024)
        )",
        "CREATE TABLE IF NOT EXISTS shared_links (
            id VARCHAR(32) PRIMARY KEY,
            file_id INTEGER NOT NULL REFERENCES files(id) ON DELETE CASCADE,
            family_id VARCHAR(36) NOT NULL REFERENCES families(id) ON DELETE CASCADE,
            password_hash VARCHAR(255),
            expires_at TIMESTAMPTZ,
            max_downloads INTEGER,
            download_count INTEGER NOT NULL DEFAULT 0,
            created_at TIMESTAMPTZ DEFAULT now(),
            created_by INTEGER REFERENCES users(id) ON DELETE SET NULL
        )",
        "CREATE TABLE IF NOT EXISTS revoked_tokens (
            jti VARCHAR(64) PRIMARY KEY,
            revoked_at TIMESTAMPTZ NOT NULL DEFAULT now()
        )",
        "CREATE TABLE IF NOT EXISTS user_sessions (
            session_id VARCHAR(64) PRIMARY KEY,
            user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
            client_type VARCHAR(20) NOT NULL DEFAULT 'web',
            token_jti VARCHAR(64),
            user_agent VARCHAR(255),
            active_family_id VARCHAR(36) REFERENCES families(id) ON DELETE SET NULL,
            created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
            last_seen_at TIMESTAMPTZ NOT NULL DEFAULT now(),
            revoked_at TIMESTAMPTZ
        )",
        "CREATE TABLE IF NOT EXISTS password_reset_otps (
            id SERIAL PRIMARY KEY,
            email VARCHAR(255) NOT NULL,
            otp_code VARCHAR(6),
            otp_code_hash VARCHAR(64),
            expires_at TIMESTAMPTZ NOT NULL,
            created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
            is_used BOOLEAN NOT NULL DEFAULT false
        )",
        "CREATE TABLE IF NOT EXISTS family_join_otps (
            id SERIAL PRIMARY KEY,
            email VARCHAR(255) NOT NULL,
            family_id VARCHAR(36) NOT NULL REFERENCES families(id) ON DELETE CASCADE,
            requested_username VARCHAR(50),
            otp_code_hash VARCHAR(64) NOT NULL,
            expires_at TIMESTAMPTZ NOT NULL,
            created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
            is_used BOOLEAN NOT NULL DEFAULT false
        )",
        "CREATE INDEX IF NOT EXISTS ix_folders_family_parent_deleted ON folders(family_id, parent_id, deleted_at)",
        "CREATE INDEX IF NOT EXISTS ix_folders_cloud_folder_id ON folders(cloud_folder_id)",
        "CREATE INDEX IF NOT EXISTS ix_folders_google_drive_folder_id ON folders(google_drive_folder_id)",
        "CREATE INDEX IF NOT EXISTS ix_folders_deleted_at ON folders(deleted_at)",
        "CREATE INDEX IF NOT EXISTS ix_folders_deletion_batch_id ON folders(deletion_batch_id)",
        "CREATE INDEX IF NOT EXISTS ix_files_family_folder_deleted ON files(family_id, folder_id, deleted_at)",
        "CREATE INDEX IF NOT EXISTS ix_files_family_deleted ON files(family_id, deleted_at)",
        "CREATE INDEX IF NOT EXISTS ix_files_cloud_file_id ON files(cloud_file_id)",
        "CREATE INDEX IF NOT EXISTS ix_files_google_drive_file_id ON files(google_drive_file_id)",
        "CREATE INDEX IF NOT EXISTS ix_files_local_file_id ON files(local_file_id)",
        "CREATE INDEX IF NOT EXISTS ix_files_pending_sync_retry ON files(pending_sync, sync_retry_count)",
        "CREATE INDEX IF NOT EXISTS ix_files_pending_sync_at ON files(pending_sync_at)",
        "CREATE INDEX IF NOT EXISTS ix_files_lock_acquired_at ON files(lock_acquired_at)",
        "CREATE INDEX IF NOT EXISTS ix_files_lock_holder ON files(lock_holder)",
        "CREATE INDEX IF NOT EXISTS ix_files_storage_account_id ON files(storage_account_id)",
        "CREATE INDEX IF NOT EXISTS ix_audit_logs_family_timestamp ON audit_logs(family_id, timestamp)",
        "CREATE INDEX IF NOT EXISTS ix_storage_accounts_user_id ON storage_accounts(user_id)",
        "CREATE INDEX IF NOT EXISTS ix_password_reset_otps_email ON password_reset_otps(email)",
        "CREATE INDEX IF NOT EXISTS ix_password_reset_otps_hash ON password_reset_otps(otp_code_hash)",
        "CREATE INDEX IF NOT EXISTS ix_family_join_otps_lookup ON family_join_otps(email, family_id, is_used)",
        "CREATE INDEX IF NOT EXISTS ix_user_sessions_user_revoked ON user_sessions(user_id, revoked_at)",
        // Ensure BIGINT on pre-existing PG schemas (idempotent)
        "ALTER TABLE IF EXISTS storage_accounts ALTER COLUMN cached_quota_total TYPE BIGINT",
        "ALTER TABLE IF EXISTS storage_accounts ALTER COLUMN cached_quota_used TYPE BIGINT",
        "ALTER TABLE IF EXISTS families ALTER COLUMN storage_quota_bytes TYPE BIGINT",
        "ALTER TABLE IF EXISTS files ALTER COLUMN size_bytes TYPE BIGINT",
        "ALTER TABLE IF EXISTS user_sessions ADD COLUMN IF NOT EXISTS active_family_id VARCHAR(36) REFERENCES families(id) ON DELETE SET NULL",
    ];

    // Run all idempotent DDL statements in a single simple-protocol round-trip (~1s vs ~30s on Neon)
    let batch_sql = stmts.join(";\n");
    sqlx::raw_sql(&batch_sql).execute(pool).await?;
    Ok(())
}

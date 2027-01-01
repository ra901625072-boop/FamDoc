use std::env;
use std::path::Path;

pub const DEFAULT_JWT_SECRET: &str = "super-secret-family-document-vault-key-1234567890";

#[derive(Debug, Clone)]
pub struct AppConfig {
    pub app_env: String,
    pub host: String,
    pub port: u16,
    pub backend_url: String,
    pub frontend_url: String,
    pub serve_frontend: bool,
    pub cors_origins: Vec<String>,

    pub database_url: String,
    pub database_url_unpooled: String,
    pub backup_database_url: String,
    pub backup_database_url_unpooled: String,
    pub ha_enabled: bool,
    pub ha_failover_threshold: u32,
    pub ha_failback_threshold: u32,
    pub ha_recovery_probe_seconds: u64,
    pub backup_interval_minutes: u64,
    pub checksum_interval_hours: u64,

    pub jwt_secret: String,
    pub is_default_jwt_secret: bool,
    pub jwt_algorithm: String,
    pub access_token_expire_minutes: i64,
    pub storage_config_encryption_key: Option<String>,
    pub internal_api_secret: Option<String>,

    pub google_service_account_file: String,
    pub google_folder_id: String,
    pub google_client_id: String,
    pub google_client_secret: String,

    pub r2_account_id: String,
    pub r2_access_key_id: String,
    pub r2_secret_access_key: String,
    pub r2_bucket_name: String,
    pub r2_endpoint_url: String,
    pub r2_public_domain: String,
    pub default_storage_tier: String,

    pub virustotal_api_key: String,
    pub sync_poll_interval_seconds: u64,
    pub sync_batch_size: i64,
    pub health_check_cache_ttl: u64,

    pub dashboard_cache_ttl: u64,
    pub folder_listing_cache_ttl: u64,
    pub search_cache_ttl: u64,

    pub smtp_host: String,
    pub smtp_port: u16,
    pub smtp_username: String,
    pub smtp_password: String,
    pub smtp_from_email: String,
    pub smtp_tls: bool,
    pub smtp_ssl: bool,
    pub resend_api_key: String,

    pub redis_url: Option<String>,
    pub max_file_size_mb: usize,
    pub local_vault_dir: String,
    pub frontend_dir: String,
}

impl AppConfig {
    /// Load configuration from environment (plus optional `.env` only when not already set).
    pub fn from_env() -> Self {
        let local_env = Path::new(".env");
        if local_env.exists() {
            let _ = dotenvy::from_path(local_env);
        }

        let app_env = env_str("APP_ENV", "production");
        let port = env_str("PORT", "8000").parse::<u16>().unwrap_or(8000);
        let host = env_str("HOST", "0.0.0.0");

        let backend_url = env_str("BACKEND_URL", "http://localhost:8000");
        let frontend_url = env_str("FRONTEND_URL", "http://localhost:8000");

        let has_railway_or_port = env::var("RAILWAY_ENVIRONMENT").is_ok()
            || env::var("RAILWAY_STATIC_URL").is_ok()
            || env::var("PORT").is_ok();
        let serve_frontend_default = if has_railway_or_port { "false" } else { "true" };
        let serve_frontend = env_bool("SERVE_FRONTEND", serve_frontend_default == "true");

        let cors_raw = env_str("CORS_ORIGINS", "");
        let cors_origins = if !cors_raw.is_empty() {
            cors_raw
                .split(',')
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect()
        } else {
            vec![
                frontend_url.clone(),
                "http://localhost:8000".to_string(),
                "http://127.0.0.1:8000".to_string(),
                "http://localhost:5173".to_string(),
                "http://127.0.0.1:5173".to_string(),
                "http://localhost:3000".to_string(),
                "http://127.0.0.1:3000".to_string(),
            ]
        };

        let database_url =
            normalize_database_url(&env_str("DATABASE_URL", "sqlite:///./family_documents.db"));
        let raw_unpooled = env_str("DATABASE_URL_UNPOOLED", "");
        let database_url_unpooled = if raw_unpooled.is_empty() {
            database_url.clone()
        } else {
            normalize_database_url(&raw_unpooled)
        };

        let backup_database_url = normalize_database_url(&env_str("BACKUP_DATABASE_URL", ""));
        let raw_backup_unpooled = env_str("BACKUP_DATABASE_URL_UNPOOLED", "");
        let backup_database_url_unpooled = if raw_backup_unpooled.is_empty() {
            backup_database_url.clone()
        } else {
            normalize_database_url(&raw_backup_unpooled)
        };

        let jwt_secret = env_str("JWT_SECRET", DEFAULT_JWT_SECRET);
        let is_default_jwt_secret = jwt_secret == DEFAULT_JWT_SECRET;
        let storage_config_encryption_key = env::var("STORAGE_CONFIG_ENCRYPTION_KEY")
            .ok()
            .filter(|v| !v.is_empty());
        let internal_api_secret = env::var("INTERNAL_API_SECRET")
            .ok()
            .filter(|v| !v.is_empty());

        let r2_account_id = env_str("R2_ACCOUNT_ID", "");
        let r2_endpoint_default = if !r2_account_id.is_empty() {
            format!("https://{r2_account_id}.r2.cloudflarestorage.com")
        } else {
            String::new()
        };
        let r2_endpoint_url = env_str("R2_ENDPOINT_URL", &r2_endpoint_default);

        let google_sa_set = env::var("GOOGLE_SERVICE_ACCOUNT_FILE").is_ok();
        let default_tier = if google_sa_set { "google" } else { "local" };

        let redis_url = env::var("REDIS_URL").ok().filter(|v| !v.is_empty());

        Self {
            app_env,
            host,
            port,
            backend_url,
            frontend_url,
            serve_frontend,
            cors_origins,
            database_url,
            database_url_unpooled,
            backup_database_url,
            backup_database_url_unpooled,
            ha_enabled: env_bool("HA_ENABLED", false),
            ha_failover_threshold: env_u64("HA_FAILOVER_THRESHOLD", 3) as u32,
            ha_failback_threshold: env_u64("HA_FAILBACK_THRESHOLD", 3) as u32,
            ha_recovery_probe_seconds: env_u64("HA_RECOVERY_PROBE_SECONDS", 30),
            backup_interval_minutes: env_u64("BACKUP_INTERVAL_MINUTES", 30),
            checksum_interval_hours: env_u64("CHECKSUM_INTERVAL_HOURS", 24),
            jwt_secret,
            is_default_jwt_secret,
            jwt_algorithm: env_str("JWT_ALGORITHM", "HS256"),
            access_token_expire_minutes: env_u64("ACCESS_TOKEN_EXPIRE_MINUTES", 1440) as i64,
            storage_config_encryption_key,
            internal_api_secret,
            google_service_account_file: env_str(
                "GOOGLE_SERVICE_ACCOUNT_FILE",
                "service-account.json",
            ),
            google_folder_id: env_str("GOOGLE_FOLDER_ID", ""),
            google_client_id: env_str("GOOGLE_CLIENT_ID", ""),
            google_client_secret: env_str("GOOGLE_CLIENT_SECRET", ""),
            r2_account_id,
            r2_access_key_id: env_str("R2_ACCESS_KEY_ID", ""),
            r2_secret_access_key: env_str("R2_SECRET_ACCESS_KEY", ""),
            r2_bucket_name: env_str("R2_BUCKET_NAME", "famdoc-vault"),
            r2_endpoint_url,
            r2_public_domain: env_str("R2_PUBLIC_DOMAIN", ""),
            default_storage_tier: env_str("DEFAULT_STORAGE_TIER", default_tier),
            virustotal_api_key: env_str("VIRUSTOTAL_API_KEY", ""),
            sync_poll_interval_seconds: env_u64("SYNC_POLL_INTERVAL_SECONDS", 60),
            sync_batch_size: env_u64("SYNC_BATCH_SIZE", 50) as i64,
            health_check_cache_ttl: env_u64("HEALTH_CHECK_CACHE_TTL", 30),
            dashboard_cache_ttl: env_u64("DASHBOARD_CACHE_TTL", 30),
            folder_listing_cache_ttl: env_u64("FOLDER_LISTING_CACHE_TTL", 15),
            search_cache_ttl: env_u64("SEARCH_CACHE_TTL", 10),
            smtp_host: env_str("SMTP_HOST", ""),
            smtp_port: env_u64("SMTP_PORT", 587) as u16,
            smtp_username: env_str("SMTP_USERNAME", ""),
            smtp_password: env_str("SMTP_PASSWORD", ""),
            smtp_from_email: env_str("SMTP_FROM_EMAIL", ""),
            smtp_tls: env_bool("SMTP_TLS", true),
            smtp_ssl: env_bool("SMTP_SSL", false),
            resend_api_key: env_str("RESEND_API_KEY", ""),
            redis_url,
            max_file_size_mb: env_u64("MAX_FILE_SIZE_MB", 500) as usize,
            local_vault_dir: env_str("LOCAL_VAULT_DIR", "local_vault"),
            frontend_dir: env_str("FRONTEND_DIR", "../frontend/dist"),
        }
    }

    /// Enforce production startup safety matching Python `main.py`.
    pub fn validate_startup(&self) -> Result<(), String> {
        if self.is_default_jwt_secret && self.app_env != "development" {
            return Err(
                "SECURITY CRITICAL: Default JWT_SECRET is used in a production environment! Server startup aborted."
                    .to_string(),
            );
        }
        Ok(())
    }

    pub fn is_development(&self) -> bool {
        self.app_env == "development"
    }

    pub fn is_sqlite(&self) -> bool {
        self.database_url.starts_with("sqlite")
    }

    pub fn backup_configured(&self) -> bool {
        self.ha_enabled
            && !self.backup_database_url.is_empty()
            && !self.is_sqlite()
            && self.backup_database_url != self.database_url
    }

    /// Construct a minimal synthetic config for unit and integration tests.
    pub fn test_config(database_url: &str, local_vault_dir: &str) -> Self {
        Self {
            app_env: "development".to_string(),
            host: "127.0.0.1".to_string(),
            port: 0,
            backend_url: "http://127.0.0.1:8000".to_string(),
            frontend_url: "http://127.0.0.1:3000".to_string(),
            serve_frontend: false,
            cors_origins: vec![
                "http://localhost:3000".to_string(),
                "http://127.0.0.1:3000".to_string(),
            ],
            database_url: normalize_database_url(database_url),
            database_url_unpooled: normalize_database_url(database_url),
            backup_database_url: String::new(),
            backup_database_url_unpooled: String::new(),
            ha_enabled: false,
            ha_failover_threshold: 3,
            ha_failback_threshold: 3,
            ha_recovery_probe_seconds: 30,
            backup_interval_minutes: 30,
            checksum_interval_hours: 24,
            jwt_secret: "test-secret-key-famdoc-rust-suite-9876543210".to_string(),
            is_default_jwt_secret: false,
            jwt_algorithm: "HS256".to_string(),
            access_token_expire_minutes: 1440,
            storage_config_encryption_key: Some(
                "dGVzdC1lbmNyeXB0aW9uLWtleS1mb3ItY2ktZXZhbC1hYmM=".to_string(),
            ),
            internal_api_secret: Some("test-internal-secret".to_string()),
            google_service_account_file: "service-account.json".to_string(),
            google_folder_id: String::new(),
            google_client_id: String::new(),
            google_client_secret: String::new(),
            r2_account_id: String::new(),
            r2_access_key_id: String::new(),
            r2_secret_access_key: String::new(),
            r2_bucket_name: "famdoc-vault".to_string(),
            r2_endpoint_url: String::new(),
            r2_public_domain: String::new(),
            default_storage_tier: "local".to_string(),
            virustotal_api_key: String::new(),
            sync_poll_interval_seconds: 60,
            sync_batch_size: 50,
            health_check_cache_ttl: 30,
            dashboard_cache_ttl: 30,
            folder_listing_cache_ttl: 15,
            search_cache_ttl: 10,
            smtp_host: String::new(),
            smtp_port: 587,
            smtp_username: String::new(),
            smtp_password: String::new(),
            smtp_from_email: String::new(),
            smtp_tls: true,
            smtp_ssl: false,
            resend_api_key: String::new(),
            redis_url: None,
            max_file_size_mb: 500,
            local_vault_dir: local_vault_dir.to_string(),
            frontend_dir: "../frontend/dist".to_string(),
        }
    }
}

/// Normalize legacy `postgres://` and SQLAlchemy driver prefixes (`postgresql+psycopg2://`)
/// for `sqlx`, and leave SQLite URLs compatible (`sqlite:///./foo.db` -> `sqlite://./foo.db`).
pub fn normalize_database_url(url: &str) -> String {
    let trimmed = url.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let normalized = if let Some(rest) = trimmed.strip_prefix("postgres://") {
        format!("postgresql://{rest}")
    } else if let Some(rest) = trimmed.strip_prefix("postgresql+psycopg2://") {
        format!("postgresql://{rest}")
    } else if let Some(rest) = trimmed.strip_prefix("postgresql+psycopg://") {
        format!("postgresql://{rest}")
    } else if let Some(rest) = trimmed.strip_prefix("sqlite:///") {
        // Keep sqlite::memory: and normalize relative/absolute paths for sqlx
        if rest == ":memory:" {
            "sqlite::memory:".to_string()
        } else {
            format!("sqlite://{rest}")
        }
    } else {
        trimmed.to_string()
    };

    if normalized.starts_with("postgresql://")
        && !normalized.contains("sslmode=")
        && ["neon.tech", "supabase.co", "supabase.com", "pooler"]
            .iter()
            .any(|h| normalized.contains(h))
    {
        let sep = if normalized.contains('?') { '&' } else { '?' };
        format!("{normalized}{sep}sslmode=require")
    } else {
        normalized
    }
}

fn env_str(key: &str, default: &str) -> String {
    env::var(key)
        .ok()
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| default.to_string())
}

fn env_bool(key: &str, default: bool) -> bool {
    match env::var(key) {
        Ok(v) => v.eq_ignore_ascii_case("true") || v == "1" || v.eq_ignore_ascii_case("yes"),
        Err(_) => default,
    }
}

fn env_u64(key: &str, default: u64) -> u64 {
    env::var(key)
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(default)
}

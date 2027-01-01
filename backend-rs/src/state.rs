use crate::cache::FamilyCaches;
use crate::config::AppConfig;
use crate::crypto::FernetCipher;
use crate::db::ha::DbHaCoordinator;
use crate::db::DbPool;
use crate::middleware::rate_limit::PluggableRateLimiter;
use crate::storage::StorageManager;
use std::sync::Arc;

#[derive(Clone)]
pub struct AppState {
    pub config: Arc<AppConfig>,
    pub db: DbPool,
    pub fernet: FernetCipher,
    pub caches: Arc<FamilyCaches>,
    pub http_client: reqwest::Client,
    pub rate_limiter: PluggableRateLimiter,
    pub storage: StorageManager,
    pub ha: Arc<DbHaCoordinator>,
}

impl AppState {
    pub fn new(config: AppConfig, db: DbPool) -> Self {
        Self::with_ha(config, db, Arc::new(DbHaCoordinator::single_primary()))
    }

    pub fn with_ha(config: AppConfig, db: DbPool, ha: Arc<DbHaCoordinator>) -> Self {
        let cfg_arc = Arc::new(config);
        let fernet = FernetCipher::from_env_values(
            cfg_arc.storage_config_encryption_key.as_deref(),
            &cfg_arc.jwt_secret,
        );
        let caches = Arc::new(FamilyCaches::new(
            cfg_arc.dashboard_cache_ttl,
            cfg_arc.folder_listing_cache_ttl,
            cfg_arc.search_cache_ttl,
        ));
        let http_client = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(30))
            .build()
            .expect("reqwest client");
        let rate_limiter = PluggableRateLimiter::new(cfg_arc.redis_url.as_deref());
        let storage = StorageManager::new(cfg_arc.clone(), http_client.clone(), fernet.clone());

        Self {
            config: cfg_arc,
            db,
            fernet,
            caches,
            http_client,
            rate_limiter,
            storage,
            ha,
        }
    }

    pub fn current_db_mode(&self) -> &'static str {
        self.ha.mode().as_str()
    }
}

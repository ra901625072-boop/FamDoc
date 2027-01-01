use famdoc_backend::config::AppConfig;
use famdoc_backend::db::ha::{install_ha_schema, DbHaCoordinator};
use famdoc_backend::db::migrations::init_schema;
use famdoc_backend::db::DbPool;
use famdoc_backend::routes::build_router;
use famdoc_backend::services::cleanup::purge_old_recycle_bin_items;
use famdoc_backend::state::AppState;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;
use tracing_subscriber::{layer::SubscriberExt, util::SubscriberInitExt, EnvFilter};

#[tokio::main]
async fn main() {
    tracing_subscriber::registry()
        .with(EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")))
        .with(tracing_subscriber::fmt::layer())
        .init();

    let cfg = AppConfig::from_env();
    if let Err(err) = cfg.validate_startup() {
        tracing::error!("{err}");
        eprintln!("{err}");
        std::process::exit(1);
    }

    if cfg.is_default_jwt_secret {
        tracing::warn!(
            "WARNING: Using default JWT secret key. This is unsafe for production deployment."
        );
    }
    if cfg.storage_config_encryption_key.is_none() {
        tracing::warn!(
            "WARNING: STORAGE_CONFIG_ENCRYPTION_KEY is not set. Falling back to key derived from JWT_SECRET."
        );
    }

    let (db, ha) = if cfg.is_sqlite() {
        let pool = DbPool::connect_sqlite(&cfg.database_url)
            .await
            .expect("failed to connect to SQLite");
        init_schema(&pool)
            .await
            .expect("failed to run SQLite schema migrations");
        (pool, Arc::new(DbHaCoordinator::single_primary()))
    } else if cfg.backup_configured() {
        let p_run = DbPool::connect_postgres(&cfg.database_url, false)
            .await
            .ok();
        let p_mig = DbPool::connect_postgres(&cfg.database_url_unpooled, true)
            .await
            .ok();
        let b_run = DbPool::connect_postgres(&cfg.backup_database_url, false)
            .await
            .ok();
        let b_mig = DbPool::connect_postgres(&cfg.backup_database_url_unpooled, true)
            .await
            .ok();

        if let Some(ref pm) = p_mig {
            if init_schema(pm).await.is_ok() {
                if let DbPool::Postgres(ref pg) = pm {
                    let _ = install_ha_schema(pg, "neon").await;
                }
            }
        }
        if let Some(ref bm) = b_mig {
            if init_schema(bm).await.is_ok() {
                if let DbPool::Postgres(ref pg) = bm {
                    let _ = install_ha_schema(pg, "supabase").await;
                }
            }
        }

        let extract_pg = |opt: Option<DbPool>| match opt {
            Some(DbPool::Postgres(pg)) => Some(pg),
            _ => None,
        };
        let p_pg = extract_pg(p_run.clone());
        let pm_pg = extract_pg(p_mig);
        let b_pg = extract_pg(b_run.clone());
        let bm_pg = extract_pg(b_mig);

        let ha = Arc::new(DbHaCoordinator::new(
            p_pg,
            pm_pg,
            b_pg,
            bm_pg,
            true,
            cfg.ha_failover_threshold,
            cfg.ha_failback_threshold,
            cfg.ha_recovery_probe_seconds,
            cfg.backup_interval_minutes,
            cfg.checksum_interval_hours,
        ));
        ha.select_boot_mode().await;
        ha.start_background_workers();

        let active_db = p_run
            .or(b_run)
            .expect("Neither primary nor backup PostgreSQL database is reachable");
        (active_db, ha)
    } else {
        let mig_pool = DbPool::connect_postgres(&cfg.database_url_unpooled, true)
            .await
            .expect("failed to connect to Postgres (migration URL)");
        init_schema(&mig_pool)
            .await
            .expect("failed to run Postgres schema migrations");
        let pool = if cfg.database_url_unpooled != cfg.database_url {
            mig_pool.close().await;
            DbPool::connect_postgres(&cfg.database_url, false)
                .await
                .expect("failed to connect to Postgres (pooled URL)")
        } else {
            mig_pool
        };
        (pool, Arc::new(DbHaCoordinator::single_primary()))
    };

    let state = AppState::with_ha(cfg, db, ha.clone());

    // Startup interrupted-sync recovery
    state.storage.recover_interrupted_syncs(&state.db).await;

    // 30-day recycle bin retention worker
    {
        let db = state.db.clone();
        let storage = state.storage.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs(10)).await;
            loop {
                tracing::info!("Background retention cleanup worker running...");
                purge_old_recycle_bin_items(&db, &storage, 30).await;
                tokio::time::sleep(Duration::from_secs(24 * 3600)).await;
            }
        });
    }

    // Background cloud sync worker
    {
        let db = state.db.clone();
        let storage = state.storage.clone();
        let poll_secs = state.config.sync_poll_interval_seconds.max(5);
        let batch_size = state.config.sync_batch_size.max(1);
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs(15)).await;
            tracing::info!("Sync worker started (poll={poll_secs}s, batch={batch_size})");
            loop {
                let (synced, failed, skipped) = storage.sync_pending_files(&db, batch_size).await;
                if synced + failed + skipped > 0 {
                    tracing::info!(
                        "Sync worker cycle: synced={synced}, failed={failed}, skipped={skipped}"
                    );
                }
                tokio::time::sleep(Duration::from_secs(poll_secs)).await;
            }
        });
    }

    let addr: SocketAddr = format!("{}:{}", state.config.host, state.config.port)
        .parse()
        .expect("invalid listen address");
    let app = build_router(state);

    tracing::info!("FamDoc Rust backend listening on http://{addr}");
    let listener = tokio::net::TcpListener::bind(addr)
        .await
        .expect("failed to bind TCP listener");

    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(shutdown_signal())
    .await
    .expect("server error");

    ha.stop_background_workers();
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let terminate = async {
        if let Ok(mut sig) =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            sig.recv().await;
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }
    tracing::info!("Shutdown signal received");
}

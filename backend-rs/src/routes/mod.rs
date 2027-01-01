pub mod auth;
pub mod dashboard;
pub mod family;
pub mod files;
pub mod folders;
pub mod health;
pub mod recycle_bin;
pub mod search;
pub mod share;
pub mod storage_config;

use crate::middleware::ha_drain::ha_write_drain_middleware;
use crate::state::AppState;
use axum::extract::DefaultBodyLimit;
use axum::http::{HeaderValue, Method};
use axum::middleware;
use axum::routing::{delete, get, patch, post, put};
use axum::Router;
use regex::Regex;
use std::sync::Arc;
use tower_http::compression::predicate::{DefaultPredicate, Predicate, SizeAbove};
use tower_http::compression::CompressionLayer;
use tower_http::cors::{AllowHeaders, AllowOrigin, CorsLayer};
use tower_http::services::{ServeDir, ServeFile};

const CORS_REGEX: &str = r"^(https://.*\.vercel\.app|https://.*\.railway\.app|https://.*\.northflank\.app|https://.*\.famdoc\.com|http://localhost:\d+|http://127\.0\.0\.1:\d+)$";

pub fn build_router(state: AppState) -> Router {
    let exact_origins: Arc<Vec<String>> = Arc::new(state.config.cors_origins.clone());
    let regex = Arc::new(Regex::new(CORS_REGEX).expect("valid CORS regex"));

    let cors = CorsLayer::new()
        .allow_origin(AllowOrigin::predicate(move |origin: &HeaderValue, _| {
            let Ok(s) = origin.to_str() else {
                return false;
            };
            exact_origins.iter().any(|o| o == s) || regex.is_match(s)
        }))
        .allow_credentials(true)
        .allow_methods([
            Method::GET,
            Method::POST,
            Method::PUT,
            Method::PATCH,
            Method::DELETE,
            Method::OPTIONS,
            Method::HEAD,
        ])
        .allow_headers(AllowHeaders::mirror_request());

    let gzip = CompressionLayer::new()
        .gzip(true)
        .compress_when(DefaultPredicate::new().and(SizeAbove::new(500)));

    // Allow multipart uploads up to MAX_FILE_SIZE_MB + 10 MB overhead (streamed to spool file)
    let body_limit = (state.config.max_file_size_mb.saturating_add(10)) * 1024 * 1024;

    let mut router = Router::new()
        // Health & Internal Ops
        .route("/api/health", get(health::health_check))
        .route("/api/internal/db-ha-status", get(health::get_db_ha_status))
        .route("/api/internal/db-backup", post(health::trigger_db_backup))
        .route(
            "/api/internal/db-failback",
            post(health::trigger_db_failback),
        )
        .route(
            "/api/internal/cleanup-retention",
            post(health::trigger_retention_cleanup),
        )
        // Auth
        .route("/api/auth/register", post(auth::register))
        .route("/api/auth/login", post(auth::login))
        .route("/api/auth/google/verify", post(auth::google_verify))
        .route("/api/auth/family-login", post(auth::family_login))
        .route(
            "/api/auth/family-login/verify-otp",
            post(auth::family_login_verify_otp),
        )
        .route(
            "/api/auth/family-login/resend-otp",
            post(auth::family_login_resend_otp),
        )
        .route(
            "/api/auth/forgot-password/request",
            post(auth::forgot_password_request),
        )
        .route(
            "/api/auth/forgot-password/verify",
            post(auth::forgot_password_verify),
        )
        .route(
            "/api/auth/forgot-password/reset",
            post(auth::forgot_password_reset),
        )
        .route("/api/auth/me", get(auth::get_me))
        .route("/api/auth/profile", put(auth::update_profile))
        .route("/api/auth/logout", post(auth::logout))
        // Family
        .route("/api/family/setup", post(family::setup_family))
        .route("/api/family/list", get(family::list_families))
        .route("/api/family/join", post(family::join_family_authenticated))
        .route("/api/family/switch", post(family::switch_family))
        .route("/api/family/leave", post(family::leave_family))
        .route("/api/family/members", get(family::get_members))
        .route(
            "/api/family/members/{user_id}",
            delete(family::remove_member),
        )
        .route(
            "/api/family/details",
            get(family::get_details)
                .put(family::update_details)
                .post(family::update_details)
                .patch(family::update_details),
        )
        .route("/api/family/regenerate-code", post(family::regenerate_code))
        // Storage Config
        .route(
            "/api/storage/config",
            get(storage_config::get_storage_config),
        )
        .route("/api/storage/accounts", get(storage_config::list_accounts))
        .route(
            "/api/storage/accounts/{account_id}",
            patch(storage_config::update_account).delete(storage_config::delete_account),
        )
        .route(
            "/api/storage/accounts/{account_id}/disconnect",
            post(storage_config::disconnect_account),
        )
        .route(
            "/api/storage/oauth/url",
            post(storage_config::get_oauth_url),
        )
        .route(
            "/api/storage/oauth2callback",
            get(storage_config::oauth2callback),
        )
        .route(
            "/api/storage/config/mode",
            post(storage_config::update_storage_mode),
        )
        // Folders
        .route(
            "/api/folders",
            get(folders::get_folders).post(folders::create_folder),
        )
        .route(
            "/api/folders/{folder_id}",
            put(folders::rename_folder).delete(folders::delete_folder),
        )
        .route("/api/folders/{folder_id}/move", patch(folders::move_folder))
        // Files
        .route("/api/files", get(files::get_files))
        .route("/api/files/upload", post(files::upload_file))
        .route("/api/files/upload-url", post(files::get_upload_url))
        .route(
            "/api/files/upload-complete",
            post(files::complete_direct_upload),
        )
        .route(
            "/api/files/{file_id}/preview-token",
            get(files::get_preview_token),
        )
        .route("/api/files/{file_id}/download", get(files::download_file))
        .route("/api/files/{file_id}/preview", get(files::preview_file))
        .route(
            "/api/files/{file_id}",
            put(files::rename_file).delete(files::delete_file),
        )
        .route("/api/files/{file_id}/move", patch(files::move_file))
        // Recycle Bin
        .route("/api/recycle-bin", get(recycle_bin::get_recycle_bin))
        .route(
            "/api/recycle-bin/{item_type}/{item_id}/restore",
            post(recycle_bin::restore_item),
        )
        .route(
            "/api/recycle-bin/{item_type}/{item_id}/purge",
            delete(recycle_bin::purge_item),
        )
        // Search & Dashboard
        .route("/api/search", get(search::search_files))
        .route("/api/dashboard/stats", get(dashboard::get_dashboard_stats))
        // Sharing
        .route(
            "/api/files/{file_id}/share",
            post(share::create_share_link).get(share::get_file_share_links),
        )
        .route(
            "/api/shared/links/{token}",
            delete(share::revoke_share_link),
        )
        .route("/api/shared/{token}", get(share::get_public_share_info))
        .route(
            "/api/shared/{token}/download",
            post(share::download_public_shared_file),
        );

    if state.config.serve_frontend {
        let frontend_dir = std::path::PathBuf::from(&state.config.frontend_dir);
        let index_file = frontend_dir.join("index.html");
        if frontend_dir.exists() {
            let serve = ServeDir::new(&frontend_dir).not_found_service(ServeFile::new(index_file));
            router = router.fallback_service(serve);
        }
    } else {
        router = router.route("/", get(health::read_root));
    }

    router
        .layer(middleware::from_fn_with_state(
            state.clone(),
            ha_write_drain_middleware,
        ))
        .layer(DefaultBodyLimit::max(body_limit))
        .layer(cors)
        .layer(gzip)
        .with_state(state)
}

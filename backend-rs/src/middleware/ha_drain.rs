use crate::error::AppError;
use crate::state::AppState;
use axum::extract::{Request, State};
use axum::http::Method;
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};

/// Brief write-drain gate during `FAILBACK_SYNCING` preventing split-brain during outbox replay.
pub async fn ha_write_drain_middleware(
    State(state): State<AppState>,
    req: Request,
    next: Next,
) -> Response {
    let path = req.uri().path();
    let is_mutation = matches!(
        *req.method(),
        Method::POST | Method::PUT | Method::PATCH | Method::DELETE
    );
    let is_exempt = path == "/api/health" || path.starts_with("/api/internal/");

    if state.ha.ha_enabled && is_mutation && !is_exempt {
        match state.ha.track_write() {
            Ok(_guard) => next.run(req).await,
            Err(_) => AppError::ServiceUnavailableRetryAfter(
                "Database failback sync in progress. Please retry in a few seconds.".to_string(),
                5,
            )
            .into_response(),
        }
    } else {
        next.run(req).await
    }
}

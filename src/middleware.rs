use std::time::Instant;

use axum::extract::{MatchedPath, Request, State};
use axum::http::header;
use axum::middleware::Next;
use axum::response::Response;

use crate::error::AppError;
use crate::state::AppState;

struct InFlightGuard<'a> {
    state: &'a AppState,
    method: String,
}

impl Drop for InFlightGuard<'_> {
    fn drop(&mut self) {
        self.state.metrics.dec_in_flight(&self.method);
    }
}

pub async fn require_api_key(
    State(state): State<AppState>,
    req: Request,
    next: Next,
) -> Result<Response, AppError> {
    let configured = &state.cfg.api_key;
    if configured.is_empty() {
        return Ok(next.run(req).await);
    }

    let mut provided: Option<String> = None;

    if let Some(query) = req.uri().query() {
        for (k, v) in form_urlencoded::parse(query.as_bytes()) {
            if k == "api_key" && !v.is_empty() {
                provided = Some(v.into_owned());
                break;
            }
        }
    }

    if provided.is_none()
        && let Some(auth_val) = req.headers().get(header::AUTHORIZATION)
        && let Ok(auth_str) = auth_val.to_str()
        && let Some(token) = auth_str.strip_prefix("Bearer ")
    {
        provided = Some(token.to_owned());
    }

    if provided.as_deref() != Some(configured.as_str()) {
        return Err(AppError::Unauthorized(
            "Invalid or missing API key".to_owned(),
        ));
    }

    Ok(next.run(req).await)
}

pub async fn prometheus_middleware(
    State(state): State<AppState>,
    req: Request,
    next: Next,
) -> Response {
    let method = req.method().as_str().to_owned();
    let route = req
        .extensions()
        .get::<MatchedPath>()
        .map(|p| p.as_str().to_owned())
        .unwrap_or_else(|| "404 Not Found".to_owned());

    if route == "/metrics" {
        return next.run(req).await;
    }

    state.metrics.inc_in_flight(&method);
    let _guard = InFlightGuard {
        state: &state,
        method: method.clone(),
    };

    let start = Instant::now();
    let resp = next.run(req).await;
    let status = resp.status().as_u16();
    let duration = start.elapsed().as_secs_f64();

    state.metrics.record(&method, &route, status, duration);
    resp
}

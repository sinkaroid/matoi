use std::borrow::Cow;
use std::time::Instant;

use axum::extract::{MatchedPath, Request, State};
use axum::http::{Method, header};
use axum::middleware::Next;
use axum::response::Response;

use crate::error::AppError;
use crate::state::AppState;

struct InFlightGuard<'a> {
    state: &'a AppState,
    method: Cow<'static, str>,
}

impl Drop for InFlightGuard<'_> {
    fn drop(&mut self) {
        self.state.metrics.dec_in_flight(&self.method);
    }
}

fn method_label(method: &Method) -> Cow<'static, str> {
    match *method {
        Method::GET => Cow::Borrowed("GET"),
        Method::POST => Cow::Borrowed("POST"),
        Method::PUT => Cow::Borrowed("PUT"),
        Method::DELETE => Cow::Borrowed("DELETE"),
        Method::HEAD => Cow::Borrowed("HEAD"),
        Method::OPTIONS => Cow::Borrowed("OPTIONS"),
        Method::PATCH => Cow::Borrowed("PATCH"),
        _ => Cow::Owned(method.as_str().to_owned()),
    }
}

pub async fn require_api_key(
    State(state): State<AppState>,
    req: Request,
    next: Next,
) -> Result<Response, AppError> {
    let configured = state.cfg.api_key.as_str();
    if configured.is_empty() {
        return Ok(next.run(req).await);
    }

    let mut has_query_key = false;
    if let Some(query) = req.uri().query() {
        for (k, v) in form_urlencoded::parse(query.as_bytes()) {
            if k == "api_key" && !v.is_empty() {
                has_query_key = true;
                if v.as_ref() != configured {
                    return Err(AppError::Unauthorized(
                        "Invalid or missing API key".to_owned(),
                    ));
                }
                break;
            }
        }
    }

    if !has_query_key {
        let bearer_ok = req
            .headers()
            .get(header::AUTHORIZATION)
            .and_then(|auth_val| auth_val.to_str().ok())
            .and_then(|auth_str| auth_str.strip_prefix("Bearer "))
            .is_some_and(|token| token == configured);
        if !bearer_ok {
            return Err(AppError::Unauthorized(
                "Invalid or missing API key".to_owned(),
            ));
        }
    }

    Ok(next.run(req).await)
}

pub async fn prometheus_middleware(
    State(state): State<AppState>,
    req: Request,
    next: Next,
) -> Response {
    let matched = req
        .extensions()
        .get::<MatchedPath>()
        .map(MatchedPath::as_str);
    if matched == Some("/metrics") {
        return next.run(req).await;
    }

    let route = matched.unwrap_or("404 Not Found").to_owned();
    let method = method_label(req.method());

    state.metrics.inc_in_flight(&method);
    let guard = InFlightGuard {
        state: &state,
        method,
    };

    let start = Instant::now();
    let resp = next.run(req).await;
    let status = resp.status().as_u16();
    let duration = start.elapsed().as_secs_f64();

    state
        .metrics
        .record(&guard.method, &route, status, duration);
    resp
}

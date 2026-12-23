use std::time::{Duration, SystemTime, UNIX_EPOCH};

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{Html, IntoResponse, Response};
use serde::{Deserialize, Serialize};

use crate::config::APP_VERSION;
use crate::error::AppError;
use crate::models::{PostResponse, PostsResponse, QueryCompletionResponse};
use crate::providers::ProviderKind;
use crate::service::{
    get_post, get_posts, get_query_completion, normalize_limit, resolve_base_url,
};
use crate::state::AppState;

#[derive(Serialize)]
pub struct PingResponse {
    pub success: bool,
    pub status: &'static str,
}

#[derive(Serialize)]
pub struct HomeResponse {
    pub success: bool,
    pub message: &'static str,
    pub endpoint: &'static str,
    pub date: String,
    pub rss: String,
    pub heap: String,
    pub server: String,
    pub version: &'static str,
    pub uptime: String,
}

#[derive(Deserialize)]
struct IpWhoisResponse {
    #[serde(default)]
    success: bool,
    #[serde(default)]
    country: String,
    #[serde(default)]
    region: String,
    #[serde(default)]
    city: String,
}

#[derive(Deserialize)]
pub struct PostsQuery {
    #[serde(default)]
    pub tags: String,
    pub limit: Option<String>,
    pub page: Option<String>,
    #[serde(default)]
    pub shuffle: Option<String>,
    #[serde(default)]
    pub random: Option<String>,
}

#[derive(Deserialize)]
pub struct CompletionQuery {
    #[serde(default)]
    pub tags: String,
}

pub async fn ping() -> Json<PingResponse> {
    Json(PingResponse {
        success: true,
        status: "ok",
    })
}

pub async fn home(State(state): State<AppState>) -> Json<HomeResponse> {
    let server = get_server_location(&state).await;
    let (rss, heap) = read_mem_strings(&state);
    let uptime_secs = state.start_time.elapsed().as_secs();
    let uptime = format_uptime(uptime_secs);
    let date = format_unix_utc(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs(),
    );

    Json(HomeResponse {
        success: true,
        message: "Hi, I'm alive!",
        endpoint: "https://github.com/sinkaroid/matoi/blob/master/README.md#api-reference",
        date,
        rss,
        heap,
        server,
        version: APP_VERSION,
        uptime,
    })
}

async fn get_server_location(state: &AppState) -> String {
    if let Some(cached) = state.server_location.read().await.as_ref() {
        return cached.clone();
    }

    let loc = fetch_geolocation(state).await;
    if loc != "Unknown" {
        let mut guard = state.server_location.write().await;
        *guard = Some(loc.clone());
    }
    loc
}

async fn fetch_geolocation(state: &AppState) -> String {
    let Ok(resp) = state
        .send_with_direct_fallback(|c| c.get("https://ipwho.is").timeout(Duration::from_secs(3)))
        .await
    else {
        return "Unknown".to_owned();
    };

    let Ok(geo) = resp.json::<IpWhoisResponse>().await else {
        return "Unknown".to_owned();
    };

    if !geo.success || geo.country.is_empty() {
        return "Unknown".to_owned();
    }
    if !geo.region.is_empty() {
        format!("{}, {}", geo.country, geo.region)
    } else if !geo.city.is_empty() {
        format!("{}, {}", geo.country, geo.city)
    } else {
        geo.country
    }
}

fn read_mem_strings(state: &AppState) -> (String, String) {
    let (rss_bytes, vsz_bytes) = state.metrics.rss_and_vsz_bytes();
    let rss_mb = rss_bytes as f64 / 1024.0 / 1024.0;
    let vsz_mb = vsz_bytes as f64 / 1024.0 / 1024.0;
    (format!("{rss_mb:.2} MB"), format!("{vsz_mb:.2} MB"))
}

fn format_uptime(secs: u64) -> String {
    let h = secs / 3600;
    let m = (secs % 3600) / 60;
    let s = secs % 60;
    if h > 0 {
        format!("{h}h{m}m{s}s")
    } else if m > 0 {
        format!("{m}m{s}s")
    } else {
        format!("{s}s")
    }
}

fn format_unix_utc(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let hour = rem / 3_600;
    let min = (rem % 3_600) / 60;
    let sec = rem % 60;

    // Howard Hinnant's civil-from-days algorithm
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };

    format!("{year:04}-{m:02}-{d:02}T{hour:02}:{min:02}:{sec:02}Z")
}

pub async fn metrics(State(state): State<AppState>) -> Response {
    let body = state.metrics.render_prometheus();
    (
        StatusCode::OK,
        [(
            header::CONTENT_TYPE,
            "text/plain; version=0.0.4; charset=utf-8",
        )],
        body,
    )
        .into_response()
}

pub async fn swagger_ui() -> Html<&'static str> {
    Html(
        r##"<!DOCTYPE html>
<html lang="en">
<head>
  <meta charset="UTF-8" />
  <meta name="viewport" content="width=device-width, initial-scale=1.0" />
  <title>sinkaroid/matoi Documentation</title>
  <link rel="stylesheet" href="https://unpkg.com/swagger-ui-dist@5/swagger-ui.css" />
  <style>
    body { margin: 0; background-color: #fafafa; font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, sans-serif; }
    #matoi-settings { padding: 14px 24px; background: #fff; border-bottom: 1px solid #eaeaea; display: flex; flex-wrap: wrap; gap: 10px; align-items: center; justify-content: center; }
    #matoi-settings input { padding: 8px 12px; border: 1px solid #e1e4e8; border-radius: 6px; font-size: 14px; background: #f6f8fa; }
    #matoi-settings button { padding: 8px 16px; background: #2ea44f; color: #fff; border: none; border-radius: 6px; cursor: pointer; font-size: 14px; font-weight: 500; }
    .swagger-ui .topbar { display: none; }
  </style>
</head>
<body>
  <div id="matoi-settings">
    <strong>Matoi Auth</strong>
    <input type="text" id="api-key" placeholder="Enter MATOI_API_KEY" />
    <button onclick="saveApiKey()">Apply Key</button>
  </div>
  <div id="swagger-ui"></div>
  <script src="https://unpkg.com/swagger-ui-dist@5/swagger-ui-bundle.js"></script>
  <script src="https://unpkg.com/swagger-ui-dist@5/swagger-ui-standalone-preset.js"></script>
  <script>
    const keyInput = document.getElementById('api-key');
    keyInput.value = localStorage.getItem('matoi_api_key') || '';
    function saveApiKey() { localStorage.setItem('matoi_api_key', keyInput.value); }
    window.onload = function() {
      SwaggerUIBundle({
        url: "/swagger/doc.json",
        dom_id: "#swagger-ui",
        deepLinking: true,
        presets: [SwaggerUIBundle.presets.apis, SwaggerUIStandalonePreset],
        layout: "StandaloneLayout",
        requestInterceptor: function(req) {
          const key = localStorage.getItem('matoi_api_key') || '';
          if (key) req.headers['Authorization'] = 'Bearer ' + key;
          return req;
        }
      });
    };
  </script>
</body>
</html>"##,
    )
}

pub async fn swagger_json() -> Response {
    match tokio::fs::read("./docs/swagger.json").await {
        Ok(bytes) => (
            StatusCode::OK,
            [(header::CONTENT_TYPE, "application/json")],
            bytes,
        )
            .into_response(),
        Err(_) => (
            StatusCode::NOT_FOUND,
            [(header::CONTENT_TYPE, "application/json")],
            r#"{"success":false,"reason":"swagger.json not found"}"#
                .as_bytes()
                .to_vec(),
        )
            .into_response(),
    }
}

pub async fn posts_for_provider(
    provider: ProviderKind,
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<PostsQuery>,
) -> Result<Response, AppError> {
    let parsed_limit = match q.limit.as_deref() {
        Some(raw) if !raw.is_empty() => Some(
            raw.parse::<usize>()
                .map_err(|_| AppError::BadRequest("Invalid limit parameter".to_owned()))?,
        ),
        _ => None,
    };
    let limit = normalize_limit(&state.cfg, parsed_limit);

    let page = match q.page.as_deref() {
        Some(raw) if !raw.is_empty() => {
            let p = raw
                .parse::<usize>()
                .map_err(|_| AppError::BadRequest("Invalid page parameter".to_owned()))?;
            if p == 0 {
                return Err(AppError::BadRequest("Invalid page parameter".to_owned()));
            }
            p
        }
        _ => 1,
    };

    let shuffle = q
        .shuffle
        .as_deref()
        .is_some_and(|s| s.eq_ignore_ascii_case("true") || s == "1")
        || q.random
            .as_deref()
            .is_some_and(|s| s.eq_ignore_ascii_case("true") || s == "1");

    let base_url = resolve_base_url(&state.cfg, &headers);
    let posts = get_posts(&state, provider, &q.tags, limit, page, shuffle, &base_url).await?;

    if posts.is_empty() {
        return Ok((
            StatusCode::NOT_FOUND,
            Json(PostsResponse {
                success: false,
                provider: provider.slug(),
                count: 0,
                posts: Vec::new(),
            }),
        )
            .into_response());
    }

    Ok((
        StatusCode::OK,
        Json(PostsResponse {
            success: true,
            provider: provider.slug(),
            count: posts.len(),
            posts,
        }),
    )
        .into_response())
}

pub async fn post_for_provider(
    provider: ProviderKind,
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(raw_id): Path<String>,
) -> Result<Response, AppError> {
    let id = raw_id
        .trim()
        .parse::<i64>()
        .ok()
        .filter(|&n| n > 0)
        .ok_or_else(|| AppError::BadRequest("Invalid post id parameter".to_owned()))?;

    let base_url = resolve_base_url(&state.cfg, &headers);
    let Some(post) = get_post(&state, provider, id, &base_url).await? else {
        return Ok((
            StatusCode::NOT_FOUND,
            Json(PostResponse {
                success: false,
                provider: provider.slug(),
                post: None,
            }),
        )
            .into_response());
    };

    Ok((
        StatusCode::OK,
        Json(PostResponse {
            success: true,
            provider: provider.slug(),
            post: Some(post),
        }),
    )
        .into_response())
}

pub async fn completion_for_provider(
    provider: ProviderKind,
    State(state): State<AppState>,
    Query(q): Query<CompletionQuery>,
) -> Result<Response, AppError> {
    if q.tags.trim().is_empty() {
        return Err(AppError::BadRequest(
            "tags query parameter is required".to_owned(),
        ));
    }

    let tags = get_query_completion(&state, provider, &q.tags).await?;
    if tags.is_empty() {
        return Ok((
            StatusCode::NOT_FOUND,
            Json(QueryCompletionResponse {
                success: false,
                tags: Vec::new(),
            }),
        )
            .into_response());
    }

    Ok((
        StatusCode::OK,
        Json(QueryCompletionResponse {
            success: true,
            tags,
        }),
    )
        .into_response())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_unix_utc_renders_iso_timestamp() {
        assert_eq!(format_unix_utc(0), "1970-01-01T00:00:00Z");
        assert_eq!(format_unix_utc(1_700_000_000), "2023-11-14T22:13:20Z");
    }
}

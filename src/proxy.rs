use std::net::IpAddr;

use axum::body::Body;
use axum::extract::{Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::Response;
use futures_util::TryStreamExt;
use serde::Deserialize;
use url::Url;

use crate::error::AppError;
use crate::providers::ProviderKind;
use crate::state::AppState;

#[derive(Deserialize)]
pub struct MediaQuery {
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub download: Option<String>,
}

pub async fn proxy_media_for_provider(
    provider: ProviderKind,
    State(state): State<AppState>,
    req_headers: HeaderMap,
    Query(query): Query<MediaQuery>,
) -> Result<Response, AppError> {
    if query.url.trim().is_empty() {
        return Err(AppError::BadRequest("Missing url parameter".to_owned()));
    }

    let parsed = Url::parse(&query.url)
        .map_err(|_| AppError::BadRequest("Invalid url parameter".to_owned()))?;

    validate_media_url(provider, &parsed)?;

    let resp = if provider == ProviderKind::Realbooru {
        fetch_realbooru_with_fallback(&state, &parsed, &req_headers).await?
    } else {
        fetch_upstream_media(&state, provider, &query.url, &req_headers).await?
    };

    build_streaming_response(resp, query.download.as_deref(), &parsed)
}

fn validate_media_url(provider: ProviderKind, parsed: &Url) -> Result<(), AppError> {
    let scheme = parsed.scheme();
    if scheme != "http" && scheme != "https" {
        return Err(AppError::BadRequest("Invalid url scheme".to_owned()));
    }

    let host = parsed
        .host_str()
        .ok_or_else(|| AppError::BadRequest("Invalid url host".to_owned()))?
        .to_ascii_lowercase();

    if host == "localhost" || host.ends_with(".local") || host.ends_with(".internal") {
        return Err(AppError::BadRequest("Invalid media source host".to_owned()));
    }

    if let Ok(ip) = host.parse::<IpAddr>()
        && is_disallowed_ip(ip)
    {
        return Err(AppError::BadRequest("Invalid media source IP".to_owned()));
    }

    let allowed = provider.allowed_media_domains();
    if !allowed.is_empty() {
        let domain_ok = allowed.iter().any(|suffix| {
            let clean = suffix.trim_start_matches('.');
            host == clean
                || host
                    .strip_suffix(clean)
                    .is_some_and(|prefix| prefix.ends_with('.'))
        });
        if !domain_ok {
            return Err(AppError::BadRequest(
                "Invalid media source domain".to_owned(),
            ));
        }
    }

    Ok(())
}

fn is_disallowed_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || v4.is_unspecified()
                || v4.is_broadcast()
                || v4.is_multicast()
        }
        IpAddr::V6(v6) => v6.is_loopback() || v6.is_unspecified() || v6.is_multicast(),
    }
}

async fn fetch_upstream_media(
    state: &AppState,
    provider: ProviderKind,
    target_url: &str,
    req_headers: &HeaderMap,
) -> Result<reqwest::Response, AppError> {
    let resp = state
        .send_direct_with_proxy_fallback(|client| {
            let mut req = client.get(target_url);
            if !state.cfg.user_agent.is_empty() {
                req = req.header(header::USER_AGENT, &state.cfg.user_agent);
            }
            if let Some(referer) = provider.media_referer() {
                req = req.header(header::REFERER, referer);
            }
            forward_client_cache_and_range(req_headers, req)
        })
        .await
        .map_err(|_| AppError::BadGateway("Failed to fetch media from upstream".to_owned()))?;

    let status = resp.status();
    if status != reqwest::StatusCode::OK
        && status != reqwest::StatusCode::PARTIAL_CONTENT
        && status != reqwest::StatusCode::NOT_MODIFIED
    {
        return Err(AppError::BadGateway(format!(
            "Upstream media returned status {}",
            status.as_u16()
        )));
    }

    Ok(resp)
}

async fn fetch_realbooru_with_fallback(
    state: &AppState,
    parsed: &Url,
    req_headers: &HeaderMap,
) -> Result<reqwest::Response, AppError> {
    let candidates = build_realbooru_candidates(parsed);
    for candidate_url in candidates {
        if let Ok(resp) = state
            .send_direct_with_proxy_fallback(|client| {
                let mut req = client.get(&candidate_url);
                if !state.cfg.user_agent.is_empty() {
                    req = req.header(header::USER_AGENT, &state.cfg.user_agent);
                }
                req = req.header(header::REFERER, "https://realbooru.com/");
                forward_client_cache_and_range(req_headers, req)
            })
            .await
        {
            let status = resp.status();
            if status == reqwest::StatusCode::OK
                || status == reqwest::StatusCode::PARTIAL_CONTENT
                || status == reqwest::StatusCode::NOT_MODIFIED
            {
                return Ok(resp);
            }
        }
    }

    Err(AppError::BadGateway(
        "Failed to fetch media from Realbooru across all extensions".to_owned(),
    ))
}

fn build_realbooru_candidates(parsed: &Url) -> Vec<String> {
    let path_str = parsed.path();
    let original_ext = path_str
        .rsplit('/')
        .next()
        .and_then(|file| file.rfind('.').and_then(|idx| file.get(idx..)))
        .unwrap_or("");

    let extensions = [
        original_ext,
        ".jpg",
        ".png",
        ".gif",
        ".jpeg",
        ".mp4",
        ".webm",
    ];

    let mut tried = Vec::with_capacity(extensions.len());
    let mut urls = Vec::with_capacity(extensions.len());
    for ext in extensions {
        if ext.is_empty() || tried.contains(&ext) {
            continue;
        }
        tried.push(ext);

        let new_path = if !original_ext.is_empty() {
            if let Some(pos) = path_str.rfind(original_ext)
                && let (Some(head), Some(tail)) = (
                    path_str.get(..pos),
                    path_str.get(pos.saturating_add(original_ext.len())..),
                )
            {
                format!("{head}{ext}{tail}")
            } else {
                format!("{path_str}{ext}")
            }
        } else {
            format!("{path_str}{ext}")
        };

        let mut candidate = parsed.clone();
        candidate.set_path(&new_path);
        urls.push(candidate.to_string());
    }
    urls
}

fn forward_client_cache_and_range(
    req_headers: &HeaderMap,
    mut req: reqwest::RequestBuilder,
) -> reqwest::RequestBuilder {
    for h in [
        header::RANGE,
        header::IF_NONE_MATCH,
        header::IF_MODIFIED_SINCE,
    ] {
        if let Some(val) = req_headers.get(&h)
            && let Ok(rv) = reqwest::header::HeaderValue::from_bytes(val.as_bytes())
            && let Ok(name) = reqwest::header::HeaderName::from_bytes(h.as_str().as_bytes())
        {
            req = req.header(name, rv);
        }
    }
    req
}

fn build_streaming_response(
    resp: reqwest::Response,
    download_param: Option<&str>,
    parsed: &Url,
) -> Result<Response, AppError> {
    let status = StatusCode::from_u16(resp.status().as_u16()).unwrap_or(StatusCode::OK);

    let mut builder = Response::builder().status(status);

    for name in [
        header::CONTENT_TYPE,
        header::CONTENT_LENGTH,
        header::CONTENT_RANGE,
        header::ACCEPT_RANGES,
        header::CACHE_CONTROL,
        header::ETAG,
        header::LAST_MODIFIED,
    ] {
        if let Some(val) = resp.headers().get(name.as_str())
            && let Ok(hv) = HeaderValue::from_bytes(val.as_bytes())
        {
            builder = builder.header(name, hv);
        }
    }

    if !resp.headers().contains_key(header::CACHE_CONTROL.as_str()) {
        builder = builder.header(header::CACHE_CONTROL, "public, max-age=31536000");
    }

    if status == StatusCode::NOT_MODIFIED {
        return builder
            .body(Body::empty())
            .map_err(|e| AppError::Internal(format!("Failed to build 304 response: {e}")));
    }

    if matches!(download_param, Some("1" | "true")) {
        let raw_filename = parsed
            .path_segments()
            .and_then(|mut s| s.next_back())
            .filter(|s| !s.is_empty())
            .unwrap_or("media");
        let decoded = crate::providers::common::query_unescape(raw_filename);
        let sanitized = sanitize_download_filename(&decoded);
        if let Ok(hv) = HeaderValue::from_str(&format!("attachment; filename=\"{sanitized}\"")) {
            builder = builder.header(header::CONTENT_DISPOSITION, hv);
        }
    }

    let stream = resp.bytes_stream().map_err(std::io::Error::other);

    builder
        .body(Body::from_stream(stream))
        .map_err(|e| AppError::Internal(format!("Failed to build media stream: {e}")))
}

fn sanitize_download_filename(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| if c == ' ' { '_' } else { c })
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
        .collect();
    if cleaned.is_empty() {
        "media".to_owned()
    } else {
        cleaned
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn media_domain_and_ssrf_validation() {
        let ok = Url::parse("https://cdn.donmai.us/original/ab/cd/test.jpg").unwrap();
        assert!(validate_media_url(ProviderKind::Danbooru, &ok).is_ok());

        let wrong_domain = Url::parse("https://evil.example.com/a.jpg").unwrap();
        assert!(validate_media_url(ProviderKind::Danbooru, &wrong_domain).is_err());

        let ssrf_ip = Url::parse("http://127.0.0.1:8080/secret").unwrap();
        assert!(validate_media_url(ProviderKind::Yandere, &ssrf_ip).is_err());

        let ssrf_priv = Url::parse("http://192.168.1.10/admin").unwrap();
        assert!(validate_media_url(ProviderKind::KonachanCom, &ssrf_priv).is_err());
    }

    #[test]
    fn realbooru_hunt_down_candidates_dedup_and_order() {
        let u = Url::parse("https://realbooru.com/images/aa/bb/hash99.jpg").unwrap();
        let candidates = build_realbooru_candidates(&u);
        assert_eq!(
            candidates,
            vec![
                "https://realbooru.com/images/aa/bb/hash99.jpg",
                "https://realbooru.com/images/aa/bb/hash99.png",
                "https://realbooru.com/images/aa/bb/hash99.gif",
                "https://realbooru.com/images/aa/bb/hash99.jpeg",
                "https://realbooru.com/images/aa/bb/hash99.mp4",
                "https://realbooru.com/images/aa/bb/hash99.webm",
            ]
        );
    }

    #[test]
    fn sanitize_download_filename_decodes_spaces_and_strips_unsafe_chars() {
        let decoded = crate::providers::common::query_unescape("yande.re%20101%20sample%3F.png");
        assert_eq!(
            sanitize_download_filename(&decoded),
            "yande.re_101_sample.png"
        );
        assert_eq!(sanitize_download_filename("///"), "media");
    }
}

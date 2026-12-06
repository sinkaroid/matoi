use axum::http::HeaderMap;
use rand::seq::SliceRandom;

use crate::config::Config;
use crate::error::AppError;
use crate::models::Post;
use crate::providers::ProviderKind;
use crate::state::AppState;

pub fn resolve_base_url(cfg: &Config, headers: &HeaderMap) -> String {
    if !cfg.resolver_url.is_empty() {
        return cfg.resolver_url.trim_end_matches('/').to_owned();
    }

    let proto = headers
        .get("x-forwarded-proto")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.split(',').next())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("http");

    let host = headers
        .get("x-forwarded-host")
        .or_else(|| headers.get("host"))
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| format!("127.0.0.1:{}", cfg.port));

    format!("{proto}://{host}").trim_end_matches('/').to_owned()
}

pub fn resolve_matoi_urls(base_url: &str, provider: ProviderKind, posts: &mut [Post]) {
    let base = base_url.trim_end_matches('/');
    let slug = provider.slug();

    for p in posts.iter_mut() {
        if !p.file_url.is_empty() {
            let encoded: String = form_urlencoded::byte_serialize(p.file_url.as_bytes()).collect();
            p.matoi_file_url = format!("{base}/api/{slug}/media?url={encoded}");
        }
        if !p.preview_url.is_empty() {
            let encoded: String =
                form_urlencoded::byte_serialize(p.preview_url.as_bytes()).collect();
            p.matoi_preview_url = format!("{base}/api/{slug}/media?url={encoded}");
        }
        if !p.sample_url.is_empty() {
            let encoded: String =
                form_urlencoded::byte_serialize(p.sample_url.as_bytes()).collect();
            p.matoi_sample_url = format!("{base}/api/{slug}/media?url={encoded}");
        }
    }
}

pub fn normalize_limit(cfg: &Config, raw_limit: Option<usize>) -> usize {
    let max_limit = if cfg.post_rest_return_limit == 0 {
        100
    } else {
        cfg.post_rest_return_limit
    };
    let limit = raw_limit.filter(|&l| l > 0).unwrap_or(20);
    limit.min(max_limit)
}

pub async fn get_posts(
    state: &AppState,
    provider: ProviderKind,
    tags: &str,
    limit: usize,
    page: usize,
    shuffle: bool,
    base_url: &str,
) -> Result<Vec<Post>, AppError> {
    let cache_key = provider.posts_cache_key(tags, limit, page);

    if let Some(mut cached) = state.cache.get_json::<Vec<Post>>(&cache_key).await {
        resolve_matoi_urls(base_url, provider, &mut cached);
        if shuffle && !cached.is_empty() {
            cached.shuffle(&mut rand::rng());
        }
        return Ok(cached);
    }

    let mut posts = provider.fetch_posts(state, tags, limit, page).await?;

    if !posts.is_empty() {
        state.cache.set_json(&cache_key, &posts).await;
    }

    resolve_matoi_urls(base_url, provider, &mut posts);
    if shuffle && !posts.is_empty() {
        posts.shuffle(&mut rand::rng());
    }

    Ok(posts)
}

pub async fn get_query_completion(
    state: &AppState,
    provider: ProviderKind,
    query: &str,
) -> Result<Vec<String>, AppError> {
    // Strictly uncached per project rules
    provider.query_completion(state, query).await
}

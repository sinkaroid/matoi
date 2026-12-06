use std::collections::HashMap;

use serde::Deserialize;
use url::Url;

use crate::error::AppError;
use crate::models::Post;
use crate::providers::common::fetch_bytes;
use crate::state::AppState;

#[derive(Deserialize)]
struct PhilomenaResponse {
    #[serde(default)]
    images: Vec<PhilomenaImage>,
}

#[derive(Deserialize)]
struct PhilomenaImage {
    id: i64,
    #[serde(default)]
    tags: Vec<String>,
    #[serde(default)]
    source_urls: Vec<String>,
    #[serde(default)]
    representations: HashMap<String, String>,
    #[serde(default)]
    score: i64,
}

#[derive(Deserialize)]
struct PhilomenaTagResponse {
    #[serde(default)]
    tags: Vec<PhilomenaTag>,
}

#[derive(Deserialize)]
struct PhilomenaTag {
    #[serde(default)]
    name: String,
}

pub async fn fetch_philomena(
    state: &AppState,
    is_furbooru: bool,
    tags: &str,
    limit: usize,
    page: usize,
) -> Result<Vec<Post>, AppError> {
    let host = if is_furbooru {
        "furbooru.org"
    } else {
        "derpibooru.org"
    };
    let mut url = Url::parse(&format!("https://{host}/api/v1/json/search/images"))
        .map_err(|e| AppError::Internal(format!("Invalid {host} URL: {e}")))?;

    let effective_limit = if limit == 0 {
        state.cfg.post_rest_return_limit
    } else {
        limit
    };
    let api_key = if is_furbooru {
        &state.cfg.furbooru_api_key
    } else {
        &state.cfg.derpibooru_api_key
    };

    {
        let mut q = url.query_pairs_mut();
        if !tags.is_empty() {
            q.append_pair("q", tags);
        }
        q.append_pair("per_page", &effective_limit.to_string());
        q.append_pair("page", &page.to_string());
        if !api_key.is_empty() {
            q.append_pair("key", api_key);
        }
    }

    let bytes = fetch_bytes(state, url.as_str(), None, true).await?;
    parse_philomena_posts(&bytes, host)
}

fn parse_philomena_posts(bytes: &[u8], host: &str) -> Result<Vec<Post>, AppError> {
    let Some(raw) = serde_json::from_slice::<Option<PhilomenaResponse>>(bytes)
        .map_err(|e| AppError::BadGateway(format!("Failed to decode {host} JSON: {e}")))?
    else {
        return Ok(Vec::new());
    };

    let mut posts = Vec::with_capacity(raw.images.len());
    for img in raw.images {
        let Some(full_url) = img.representations.get("full").filter(|s| !s.is_empty()) else {
            continue;
        };
        let sample_url = img
            .representations
            .get("large")
            .filter(|s| !s.is_empty())
            .unwrap_or(full_url)
            .clone();
        let preview_url = img
            .representations
            .get("thumb")
            .filter(|s| !s.is_empty())
            .or_else(|| img.representations.get("thumb_small"))
            .cloned()
            .unwrap_or_default();
        let source = img.source_urls.into_iter().next().unwrap_or_default();

        let rating = img
            .tags
            .iter()
            .find(|t| is_philomena_rating(t))
            .cloned()
            .unwrap_or_else(|| "safe".to_owned());

        posts.push(Post {
            id: img.id,
            directory: String::new(),
            file_url: full_url.clone(),
            preview_url,
            sample_url,
            matoi_file_url: String::new(),
            matoi_preview_url: String::new(),
            matoi_sample_url: String::new(),
            rating,
            score: img.score,
            source,
            image: String::new(),
            tags: img.tags,
            link: format!("https://{host}/images/{}", img.id),
        });
    }

    Ok(posts)
}

fn is_philomena_rating(tag: &str) -> bool {
    matches!(
        tag,
        "explicit" | "questionable" | "suggestive" | "grimdark" | "semi-grimdark" | "grotesque"
    )
}

pub async fn complete_philomena(
    state: &AppState,
    is_furbooru: bool,
    query: &str,
) -> Result<Vec<String>, AppError> {
    let host = if is_furbooru {
        "furbooru.org"
    } else {
        "derpibooru.org"
    };
    let mut url = Url::parse(&format!("https://{host}/api/v1/json/search/tags"))
        .map_err(|e| AppError::Internal(format!("Invalid {host} tag URL: {e}")))?;
    {
        let mut q = url.query_pairs_mut();
        q.append_pair("q", &format!("*{query}*"));
        q.append_pair("per_page", "15");
    }

    let bytes = fetch_bytes(state, url.as_str(), None, true).await?;
    let Some(raw) = serde_json::from_slice::<Option<PhilomenaTagResponse>>(&bytes)
        .map_err(|e| AppError::BadGateway(format!("Failed to decode {host} tags JSON: {e}")))?
    else {
        return Ok(Vec::new());
    };

    Ok(raw
        .tags
        .into_iter()
        .filter(|t| !t.name.is_empty())
        .map(|t| t.name)
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn philomena_handles_null_and_live_derpibooru_payload() {
        assert!(
            parse_philomena_posts(b"null", "derpibooru.org")
                .unwrap()
                .is_empty()
        );

        // Live Derpibooru API payload captured from derpibooru.org (id=3944195)
        let json = br#"{"total":2513018,"images":[{"id":3944195,"tags":["bubble","cloud","safe","webm","no pony"],"source_urls":["https://archive.org/details/something-different-nightmare-edit/Something+Different+(Nightmare+Edit).flac"],"score":0,"representations":{"full":"https://derpicdn.net/img/view/2026/12/6/3944195.webm","large":"https://derpicdn.net/img/view/2026/12/6/3944195/large.webm","thumb":"https://derpicdn.net/img/view/2026/12/6/3944195/thumb.webm","thumb_small":"https://derpicdn.net/img/view/2026/12/6/3944195/thumb_small.webm"}}]}"#;
        let posts = parse_philomena_posts(json, "derpibooru.org").unwrap();
        assert_eq!(posts.len(), 1);
        assert_eq!(posts[0].id, 3_944_195);
        assert_eq!(posts[0].rating, "safe");
        assert!(posts[0].sample_url.ends_with("/large.webm"));
        assert!(posts[0].preview_url.ends_with("/thumb.webm"));
    }
}

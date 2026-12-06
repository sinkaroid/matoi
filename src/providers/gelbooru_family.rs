use serde::Deserialize;
use url::Url;

use crate::error::AppError;
use crate::models::Post;
use crate::providers::common::{
    EiyuuTableMode, deserialize_i64_flexible, deserialize_string_or_int, do_flaresolverr_request,
    fetch_bytes, fetch_html_with_fs_fallback, map_rating_standard, parse_eiyuu_tags, split_tags,
};
use crate::state::AppState;

#[derive(Deserialize)]
struct GelbooruResponse {
    #[serde(default)]
    post: Vec<GelbooruRawPost>,
}

#[derive(Deserialize)]
struct GelbooruRawPost {
    id: i64,
    #[serde(default)]
    file_url: String,
    #[serde(default)]
    preview_url: String,
    #[serde(default)]
    sample_url: String,
    #[serde(default)]
    tags: String,
    #[serde(default)]
    rating: String,
    #[serde(default, deserialize_with = "deserialize_i64_flexible")]
    score: i64,
    #[serde(default, deserialize_with = "deserialize_string_or_int")]
    directory: String,
    #[serde(default)]
    source: String,
    #[serde(default)]
    image: String,
}

pub async fn fetch_gelbooru(
    state: &AppState,
    tags: &str,
    limit: usize,
    page: usize,
) -> Result<Vec<Post>, AppError> {
    let mut url = Url::parse("https://gelbooru.com/index.php")
        .map_err(|e| AppError::Internal(format!("Invalid Gelbooru URL: {e}")))?;
    {
        let mut q = url.query_pairs_mut();
        q.append_pair("page", "dapi");
        q.append_pair("s", "post");
        q.append_pair("q", "index");
        q.append_pair("json", "1");
        q.append_pair("tags", tags);
        q.append_pair("limit", &limit.to_string());
        q.append_pair("pid", &page.saturating_sub(1).to_string());
        if !state.cfg.gelbooru_api_key.is_empty() {
            q.append_pair("api_key", &state.cfg.gelbooru_api_key);
        }
        if !state.cfg.gelbooru_user_id.is_empty() {
            q.append_pair("user_id", &state.cfg.gelbooru_user_id);
        }
    }

    let bytes = fetch_bytes(state, url.as_str(), None, true).await?;
    parse_gelbooru_posts(&bytes)
}

fn parse_gelbooru_posts(bytes: &[u8]) -> Result<Vec<Post>, AppError> {
    if bytes.iter().all(|b| b.is_ascii_whitespace()) {
        return Ok(Vec::new());
    }
    let Some(raw) = serde_json::from_slice::<Option<GelbooruResponse>>(bytes)
        .map_err(|e| AppError::BadGateway(format!("Failed to decode Gelbooru JSON: {e}")))?
    else {
        return Ok(Vec::new());
    };

    Ok(raw
        .post
        .into_iter()
        .map(|rp| Post {
            id: rp.id,
            directory: rp.directory,
            file_url: rp.file_url,
            preview_url: rp.preview_url,
            sample_url: rp.sample_url,
            matoi_file_url: String::new(),
            matoi_preview_url: String::new(),
            matoi_sample_url: String::new(),
            rating: map_rating_standard(&rp.rating),
            score: rp.score,
            source: rp.source,
            image: rp.image,
            tags: split_tags(&rp.tags),
            link: format!(
                "https://gelbooru.com/index.php?page=post&s=view&id={}",
                rp.id
            ),
        })
        .collect())
}

pub async fn complete_gelbooru(state: &AppState, query: &str) -> Result<Vec<String>, AppError> {
    let mut url = Url::parse("https://gelbooru.com/index.php")
        .map_err(|e| AppError::Internal(format!("Invalid Gelbooru tag URL: {e}")))?;
    {
        let mut q = url.query_pairs_mut();
        q.append_pair("page", "tags");
        q.append_pair("s", "list");
        q.append_pair("tags", &format!("*{query}*"));
        q.append_pair("sort", "desc");
        q.append_pair("order_by", "index_count");
    }

    let html = fetch_html_with_fs_fallback(state, url.as_str()).await?;
    Ok(parse_eiyuu_tags(&html, EiyuuTableMode::GelbooruFamily))
}

#[derive(Deserialize)]
struct Rule34RawPost {
    id: i64,
    #[serde(default)]
    file_url: String,
    #[serde(default)]
    preview_url: String,
    #[serde(default)]
    sample_url: String,
    #[serde(default)]
    tags: String,
    #[serde(default)]
    rating: String,
    #[serde(default, deserialize_with = "deserialize_i64_flexible")]
    score: i64,
    #[serde(default, deserialize_with = "deserialize_string_or_int")]
    directory: String,
    #[serde(default)]
    source: String,
    #[serde(default)]
    image: String,
}

pub async fn fetch_rule34(
    state: &AppState,
    tags: &str,
    limit: usize,
    page: usize,
) -> Result<Vec<Post>, AppError> {
    let mut url = Url::parse("https://api.rule34.xxx/index.php")
        .map_err(|e| AppError::Internal(format!("Invalid Rule34 URL: {e}")))?;
    {
        let mut q = url.query_pairs_mut();
        q.append_pair("page", "dapi");
        q.append_pair("s", "post");
        q.append_pair("q", "index");
        q.append_pair("json", "1");
        q.append_pair("tags", tags);
        q.append_pair("limit", &limit.to_string());
        q.append_pair("pid", &page.saturating_sub(1).to_string());
        if !state.cfg.rule34_api_key.is_empty() {
            q.append_pair("api_key", &state.cfg.rule34_api_key);
        }
        if !state.cfg.rule34_api_id.is_empty() {
            q.append_pair("user_id", &state.cfg.rule34_api_id);
        }
    }

    let bytes = fetch_bytes(state, url.as_str(), None, true).await?;
    parse_rule34_posts(&bytes)
}

fn parse_rule34_posts(bytes: &[u8]) -> Result<Vec<Post>, AppError> {
    if bytes.iter().all(|b| b.is_ascii_whitespace()) {
        return Ok(Vec::new());
    }
    let Some(raw_posts) = serde_json::from_slice::<Option<Vec<Rule34RawPost>>>(bytes)
        .map_err(|e| AppError::BadGateway(format!("Failed to decode Rule34 JSON: {e}")))?
    else {
        return Ok(Vec::new());
    };

    Ok(raw_posts
        .into_iter()
        .map(|rp| Post {
            id: rp.id,
            directory: rp.directory,
            file_url: rp.file_url,
            preview_url: rp.preview_url,
            sample_url: rp.sample_url,
            matoi_file_url: String::new(),
            matoi_preview_url: String::new(),
            matoi_sample_url: String::new(),
            rating: map_rating_standard(&rp.rating),
            score: rp.score,
            source: rp.source,
            image: rp.image,
            tags: split_tags(&rp.tags),
            link: format!("https://rule34.xxx/index.php?page=post&s=view&id={}", rp.id),
        })
        .collect())
}

#[derive(Deserialize)]
struct Rule34AutocompleteEntry {
    #[serde(default)]
    value: String,
}

fn parse_rule34_autocomplete(bytes: &[u8]) -> Result<Vec<String>, AppError> {
    if bytes.iter().all(|b| b.is_ascii_whitespace()) {
        return Ok(Vec::new());
    }
    let Some(entries) = serde_json::from_slice::<Option<Vec<Rule34AutocompleteEntry>>>(bytes)
        .map_err(|e| AppError::BadGateway(format!("Failed to decode Rule34 autocomplete: {e}")))?
    else {
        return Ok(Vec::new());
    };

    Ok(entries
        .into_iter()
        .filter_map(|entry| {
            let trimmed = entry.value.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(html_escape::decode_html_entities(trimmed).into_owned())
            }
        })
        .collect())
}

async fn fetch_rule34_autocomplete(state: &AppState, query: &str) -> Result<Vec<String>, AppError> {
    let mut url = Url::parse("https://ac.rule34.xxx/autocomplete.php")
        .map_err(|e| AppError::Internal(format!("Invalid Rule34 autocomplete URL: {e}")))?;
    url.query_pairs_mut().append_pair("q", query);

    let bytes = fetch_bytes(state, url.as_str(), None, true).await?;
    parse_rule34_autocomplete(&bytes)
}

pub async fn complete_rule34(state: &AppState, query: &str) -> Result<Vec<String>, AppError> {
    let mut url = Url::parse("https://rule34.xxx/index.php")
        .map_err(|e| AppError::Internal(format!("Invalid Rule34 tag URL: {e}")))?;
    {
        let mut q = url.query_pairs_mut();
        q.append_pair("page", "tags");
        q.append_pair("s", "list");
        q.append_pair("tags", &format!("*{query}*"));
        q.append_pair("sort", "desc");
        q.append_pair("order_by", "index_count");
    }

    match fetch_bytes(state, url.as_str(), None, false).await {
        Ok(bytes) => {
            let html = String::from_utf8_lossy(&bytes);
            Ok(parse_eiyuu_tags(&html, EiyuuTableMode::GelbooruFamily))
        }
        Err(direct_err) => {
            if let Ok(tags) = fetch_rule34_autocomplete(state, query).await {
                return Ok(tags);
            }
            let msg = direct_err.to_string();
            if (msg.contains("403") || msg.contains("503"))
                && !state.cfg.flaresolverr_url.is_empty()
            {
                let html = do_flaresolverr_request(state, url.as_str()).await?;
                return Ok(parse_eiyuu_tags(&html, EiyuuTableMode::GelbooruFamily));
            }
            Err(direct_err)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gelbooru_handles_null_empty_and_real_post_shape() {
        assert!(parse_gelbooru_posts(b"null").unwrap().is_empty());
        assert!(parse_gelbooru_posts(b"   ").unwrap().is_empty());

        let empty_attrs = br#"{"@attributes":{"limit":100,"offset":0,"count":0}}"#;
        assert!(parse_gelbooru_posts(empty_attrs).unwrap().is_empty());

        // Captured Gelbooru JSON structure (`@attributes` + `post` array with `"general"` rating)
        let populated = br#"{"@attributes":{"limit":1,"offset":0,"count":1},"post":[{"id":11200451,"directory":"e8/25","image":"e825b31a7d1e9a4c5b2f8e9c0a1d4f62.jpg","file_url":"https://img3.gelbooru.com/images/e8/25/e825b31a7d1e9a4c5b2f8e9c0a1d4f62.jpg","preview_url":"https://img3.gelbooru.com/thumbnails/e8/25/thumbnail_e825b31a7d1e9a4c5b2f8e9c0a1d4f62.jpg","sample_url":"","tags":"1girl yuri","rating":"general","score":14,"source":"https://example.com/art"}]}"#;
        let posts = parse_gelbooru_posts(populated).unwrap();
        assert_eq!(posts.len(), 1);
        assert_eq!(posts[0].rating, "s");
        assert_eq!(posts[0].directory, "e8/25");
        assert_eq!(posts[0].score, 14);
    }

    #[test]
    fn rule34_handles_empty_null_and_real_live_post() {
        assert!(parse_rule34_posts(b"   ").unwrap().is_empty());
        assert!(parse_rule34_posts(b"null").unwrap().is_empty());

        // Trimmed live capture from api.rule34.xxx (id=19568563, numeric directory)
        let raw = br#"[{"preview_url":"https:\/\/api-cdn.rule34.xxx\/thumbnails\/1827\/thumbnail_86d5d6bf016e77746943c1dbfe14b182.jpg","sample_url":"https:\/\/api-cdn.rule34.xxx\/samples\/1827\/sample_86d5d6bf016e77746943c1dbfe14b182.jpg","file_url":"https:\/\/api-cdn.rule34.xxx\/images\/1827\/86d5d6bf016e77746943c1dbfe14b182.png","directory":1827,"hash":"86d5d6bf016e77746943c1dbfe14b182","width":3328,"height":2688,"id":19568563,"image":"86d5d6bf016e77746943c1dbfe14b182.png","change":1796577504,"owner":"whats_that","parent_id":0,"rating":"explicit","sample":true,"sample_height":687,"sample_width":850,"score":1,"tags":"animal_ears atago_(azur_lane) azur_lane yuri"}]"#;
        let posts = parse_rule34_posts(raw).unwrap();
        assert_eq!(posts[0].id, 19_568_563);
        assert_eq!(posts[0].directory, "1827");
        assert_eq!(posts[0].rating, "e");
    }

    #[test]
    fn rule34_autocomplete_parses_live_capture_and_null() {
        assert!(parse_rule34_autocomplete(b"null").unwrap().is_empty());
        let raw = br#"[{"label":"jeanne_alter (4744)","value":"jeanne_alter","type":"character"},{"label":"jeanne_d&#039;arc_(fate) (4669)","value":"jeanne_d&#039;arc_(fate)","type":"character"}]"#;
        let tags = parse_rule34_autocomplete(raw).unwrap();
        assert_eq!(tags, vec!["jeanne_alter", "jeanne_d'arc_(fate)"]);
    }
}

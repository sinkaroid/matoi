use serde::Deserialize;
use url::Url;

use crate::error::AppError;
use crate::models::Post;
use crate::providers::common::{
    EiyuuTableMode, deserialize_i64_flexible, deserialize_string_or_int, fetch_bytes,
    fetch_html_with_fs_fallback, map_rating_standard, parse_eiyuu_tags, split_tags,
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
    let raw: GelbooruResponse = serde_json::from_slice(bytes)
        .map_err(|e| AppError::BadGateway(format!("Failed to decode Gelbooru JSON: {e}")))?;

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
    let raw_posts: Vec<Rule34RawPost> = serde_json::from_slice(bytes)
        .map_err(|e| AppError::BadGateway(format!("Failed to decode Rule34 JSON: {e}")))?;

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

    let html = fetch_html_with_fs_fallback(state, url.as_str()).await?;
    Ok(parse_eiyuu_tags(&html, EiyuuTableMode::GelbooruFamily))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gelbooru_empty_and_general_rating() {
        let empty = br#"{"@attributes":{"limit":20,"offset":0,"count":0}}"#;
        assert!(parse_gelbooru_posts(empty).unwrap().is_empty());

        let populated = br#"{"@attributes":{"count":1},"post":[{"id":123,"directory":"ab/cd","image":"img.jpg","file_url":"https://img3.gelbooru.com/images/ab/cd/img.jpg","preview_url":"https://img3.gelbooru.com/thumbnails/ab/cd/thumbnail_img.jpg","sample_url":"","tags":"1girl landscape","rating":"general","score":9,"source":""}]}"#;
        let posts = parse_gelbooru_posts(populated).unwrap();
        assert_eq!(posts.len(), 1);
        assert_eq!(posts[0].rating, "s");
        assert_eq!(posts[0].directory, "ab/cd");
    }

    #[test]
    fn rule34_handles_empty_body_and_int_directory() {
        assert!(parse_rule34_posts(b"   ").unwrap().is_empty());

        let raw = br#"[{"id":77,"directory":4902,"image":"a.png","file_url":"https://api-cdn.rule34.xxx/images/4902/a.png","preview_url":"https://api-cdn.rule34.xxx/thumbnails/4902/thumbnail_a.jpg","sample_url":"","tags":"blue_hair","rating":"explicit","score":12,"source":"","sample":false}]"#;
        let posts = parse_rule34_posts(raw).unwrap();
        assert_eq!(posts[0].directory, "4902");
        assert_eq!(posts[0].rating, "e");
    }
}

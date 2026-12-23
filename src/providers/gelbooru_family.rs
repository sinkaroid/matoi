use std::time::Duration;

use futures_util::future::join_all;
use serde::Deserialize;
use url::Url;

use crate::error::AppError;
use crate::models::Post;
use crate::providers::ProviderKind;
use crate::providers::common::{
    EiyuuTableMode, TagCategories, deserialize_i64_flexible, deserialize_null_default_string,
    deserialize_string_or_int, do_flaresolverr_request, fetch_bytes, fetch_bytes_optional,
    fetch_html_with_fs_fallback, map_rating_standard, parse_booru_post_details, parse_eiyuu_tags,
    push_unique, split_tags,
};
use crate::state::AppState;

const TAG_TYPE_CACHE_TTL: Duration = Duration::from_secs(86_400);
const TAG_ENRICH_TIMEOUT: Duration = Duration::from_secs(18);

#[derive(Deserialize)]
struct GelbooruResponse {
    #[serde(default)]
    post: Vec<DapiRawPost>,
}

#[derive(Deserialize)]
struct DapiRawPost {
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
    #[serde(default, deserialize_with = "deserialize_null_default_string")]
    source: String,
    #[serde(default, deserialize_with = "deserialize_null_default_string")]
    image: String,
    #[serde(default, deserialize_with = "deserialize_null_default_string")]
    owner: String,
}

#[derive(Deserialize)]
struct DapiXmlTags {
    #[serde(rename = "tag", default)]
    tags: Vec<DapiXmlTag>,
}

#[derive(Deserialize)]
struct DapiXmlTag {
    #[serde(rename = "@type", default)]
    kind: String,
    #[serde(rename = "@name", default)]
    name: String,
}

fn map_dapi_posts(raw_posts: Vec<DapiRawPost>, link_prefix: &str) -> Vec<Post> {
    raw_posts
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
            artists: Vec::new(),
            characters: Vec::new(),
            copyrights: Vec::new(),
            uploader: rp.owner,
            link: format!("{link_prefix}{}", rp.id),
        })
        .collect()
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
        append_dapi_auth(&mut q, state, ProviderKind::Gelbooru);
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

    Ok(map_dapi_posts(
        raw.post,
        "https://gelbooru.com/index.php?page=post&s=view&id=",
    ))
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
        append_dapi_auth(&mut q, state, ProviderKind::Rule34);
    }

    let bytes = fetch_bytes(state, url.as_str(), None, true).await?;
    parse_rule34_posts(&bytes)
}

fn parse_rule34_posts(bytes: &[u8]) -> Result<Vec<Post>, AppError> {
    if bytes.iter().all(|b| b.is_ascii_whitespace()) {
        return Ok(Vec::new());
    }
    let Some(raw_posts) = serde_json::from_slice::<Option<Vec<DapiRawPost>>>(bytes)
        .map_err(|e| AppError::BadGateway(format!("Failed to decode Rule34 JSON: {e}")))?
    else {
        return Ok(Vec::new());
    };

    Ok(map_dapi_posts(
        raw_posts,
        "https://rule34.xxx/index.php?page=post&s=view&id=",
    ))
}

fn append_dapi_auth<'a>(
    q: &mut url::form_urlencoded::Serializer<'_, url::UrlQuery<'a>>,
    state: &AppState,
    provider: ProviderKind,
) {
    match provider {
        ProviderKind::Gelbooru => {
            if !state.cfg.gelbooru_api_key.is_empty() {
                q.append_pair("api_key", &state.cfg.gelbooru_api_key);
            }
            if !state.cfg.gelbooru_user_id.is_empty() {
                q.append_pair("user_id", &state.cfg.gelbooru_user_id);
            }
        }
        ProviderKind::Rule34 => {
            if !state.cfg.rule34_api_key.is_empty() {
                q.append_pair("api_key", &state.cfg.rule34_api_key);
            }
            if !state.cfg.rule34_api_id.is_empty() {
                q.append_pair("user_id", &state.cfg.rule34_api_id);
            }
        }
        _ => {}
    }
}

fn dapi_endpoints(provider: ProviderKind) -> Result<(&'static str, &'static str), AppError> {
    match provider {
        ProviderKind::Gelbooru => Ok((
            "https://gelbooru.com/index.php",
            "https://gelbooru.com/index.php",
        )),
        ProviderKind::Rule34 => Ok((
            "https://api.rule34.xxx/index.php",
            "https://rule34.xxx/index.php",
        )),
        _ => Err(AppError::Internal(format!(
            "Unsupported DAPI provider: {}",
            provider.slug()
        ))),
    }
}

pub async fn fetch_gelbooru_post(state: &AppState, id: i64) -> Result<Option<Post>, AppError> {
    fetch_dapi_single_post(state, ProviderKind::Gelbooru, id).await
}

pub async fn fetch_rule34_post(state: &AppState, id: i64) -> Result<Option<Post>, AppError> {
    fetch_dapi_single_post(state, ProviderKind::Rule34, id).await
}

async fn fetch_dapi_single_post(
    state: &AppState,
    provider: ProviderKind,
    id: i64,
) -> Result<Option<Post>, AppError> {
    let (api_base, html_base) = dapi_endpoints(provider)?;
    let mut url = Url::parse(api_base)
        .map_err(|e| AppError::Internal(format!("Invalid {} URL: {e}", provider.slug())))?;
    {
        let mut q = url.query_pairs_mut();
        q.append_pair("page", "dapi");
        q.append_pair("s", "post");
        q.append_pair("q", "index");
        q.append_pair("json", "1");
        q.append_pair("id", &id.to_string());
        append_dapi_auth(&mut q, state, provider);
    }

    let Some(bytes) = fetch_bytes_optional(state, url.as_str(), None, true).await? else {
        return Ok(None);
    };
    let mut posts = match provider {
        ProviderKind::Gelbooru => parse_gelbooru_posts(&bytes)?,
        ProviderKind::Rule34 => parse_rule34_posts(&bytes)?,
        _ => Vec::new(),
    };
    if posts.is_empty() {
        return Ok(None);
    }
    let mut post = posts.swap_remove(0);

    // 1) Try HTML detail sidebar (skip wasted direct attempt on Rule34 when FlareSolverr is unconfigured)
    let try_html = provider != ProviderKind::Rule34 || !state.cfg.flaresolverr_url.is_empty();
    if try_html {
        let html_url = format!("{html_base}?page=post&s=view&id={id}");
        if let Ok(html) = fetch_html_with_fs_fallback(state, &html_url).await {
            let (cats, uploader) = parse_booru_post_details(&html);
            if !cats.is_empty() {
                post.artists = cats.artists;
                post.characters = cats.characters;
                post.copyrights = cats.copyrights;
                if post.uploader.is_empty() && !uploader.is_empty() {
                    post.uploader = uploader;
                }
                return Ok(Some(post));
            }
        }
    }

    // 2) Best-effort bounded enrichment via DAPI s=tag backed by 24h Redis tag cache
    let mut cats = TagCategories::default();
    if tokio::time::timeout(
        TAG_ENRICH_TIMEOUT,
        enrich_tags_via_dapi_tag_api(state, provider, api_base, &post.tags, &mut cats),
    )
    .await
    .is_err()
    {
        tracing::debug!(
            "DAPI tag enrichment timed out after {}s for {} post {id}",
            TAG_ENRICH_TIMEOUT.as_secs(),
            provider.slug()
        );
    }
    post.artists = cats.artists;
    post.characters = cats.characters;
    post.copyrights = cats.copyrights;
    Ok(Some(post))
}

async fn enrich_tags_via_dapi_tag_api(
    state: &AppState,
    provider: ProviderKind,
    api_base: &str,
    tags: &[String],
    cats: &mut TagCategories,
) {
    let slug = provider.slug();
    for chunk in tags.chunks(15) {
        let batch = join_all(
            chunk
                .iter()
                .map(|tag| resolve_single_tag_category(state, provider, slug, api_base, tag)),
        )
        .await;
        for (tag, category) in chunk.iter().zip(batch) {
            match category.as_deref() {
                Some("artist") => push_unique(&mut cats.artists, tag.to_owned()),
                Some("character") => push_unique(&mut cats.characters, tag.to_owned()),
                Some("copyright") => push_unique(&mut cats.copyrights, tag.to_owned()),
                _ => {}
            }
        }
    }
}

async fn resolve_single_tag_category(
    state: &AppState,
    provider: ProviderKind,
    slug: &str,
    api_base: &str,
    tag: &str,
) -> Option<String> {
    let cache_key = format!("tagtype:{slug}:{tag}");
    if let Some(cached) = state.cache.get_json::<String>(&cache_key).await {
        return Some(cached);
    }

    let mut url = Url::parse(api_base).ok()?;
    {
        let mut q = url.query_pairs_mut();
        q.append_pair("page", "dapi");
        q.append_pair("s", "tag");
        q.append_pair("q", "index");
        q.append_pair("name", tag);
        append_dapi_auth(&mut q, state, provider);
    }

    let bytes = fetch_bytes_optional(state, url.as_str(), None, false)
        .await
        .ok()??;
    let category = parse_dapi_tag_type_xml(&bytes, tag)?.to_owned();
    state
        .cache
        .set_json_with_ttl(&cache_key, &category, TAG_TYPE_CACHE_TTL)
        .await;
    Some(category)
}

fn parse_dapi_tag_type_xml(bytes: &[u8], expected_tag: &str) -> Option<&'static str> {
    let xml_str = std::str::from_utf8(bytes).ok()?;
    let parsed: DapiXmlTags = quick_xml::de::from_str(xml_str).ok()?;
    let tag = parsed
        .tags
        .iter()
        .find(|t| t.name == expected_tag)
        .or_else(|| parsed.tags.first())?;
    match tag.kind.trim() {
        "1" => Some("artist"),
        "3" => Some("copyright"),
        "4" => Some("character"),
        "5" => Some("meta"),
        _ => Some("general"),
    }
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
        assert_eq!(posts[0].uploader, "whats_that");

        let xml_tag = br#"<?xml version="1.0" encoding="UTF-8"?><tags type="array"><tag type="1" count="199" name="valenthania" ambiguous="false" id="22881475"/></tags>"#;
        assert_eq!(
            parse_dapi_tag_type_xml(xml_tag, "valenthania"),
            Some("artist")
        );
    }

    #[test]
    fn rule34_autocomplete_parses_live_capture_and_null() {
        assert!(parse_rule34_autocomplete(b"null").unwrap().is_empty());
        let raw = br#"[{"label":"jeanne_alter (4744)","value":"jeanne_alter","type":"character"},{"label":"jeanne_d&#039;arc_(fate) (4669)","value":"jeanne_d&#039;arc_(fate)","type":"character"}]"#;
        let tags = parse_rule34_autocomplete(raw).unwrap();
        assert_eq!(tags, vec!["jeanne_alter", "jeanne_d'arc_(fate)"]);
    }
}

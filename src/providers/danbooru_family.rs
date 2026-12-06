use serde::Deserialize;
use url::Url;

use crate::error::AppError;
use crate::models::Post;
use crate::providers::common::{fetch_bytes, split_tags};
use crate::state::AppState;

#[derive(Deserialize)]
struct DanbooruRawPost<'a> {
    id: i64,
    #[serde(default)]
    file_url: &'a str,
    #[serde(default)]
    large_file_url: &'a str,
    #[serde(default)]
    preview_file_url: &'a str,
    #[serde(default)]
    tag_string: String,
    #[serde(default)]
    rating: &'a str,
    #[serde(default)]
    score: i64,
    #[serde(default)]
    source: String,
}

#[derive(Deserialize)]
struct DanbooruTag<'a> {
    #[serde(default)]
    name: &'a str,
}

pub async fn fetch_danbooru(
    state: &AppState,
    tags: &str,
    limit: usize,
    page: usize,
) -> Result<Vec<Post>, AppError> {
    let mut url = Url::parse("https://danbooru.donmai.us/posts.json")
        .map_err(|e| AppError::Internal(format!("Invalid Danbooru URL: {e}")))?;

    let effective_limit = if limit == 0 {
        state.cfg.post_rest_return_limit
    } else {
        limit
    };

    {
        let mut q = url.query_pairs_mut();
        if !state.cfg.danbooru_api_id.is_empty() && !state.cfg.danbooru_api_key.is_empty() {
            q.append_pair("login", &state.cfg.danbooru_api_id);
            q.append_pair("api_key", &state.cfg.danbooru_api_key);
        }
        if !tags.is_empty() {
            q.append_pair("tags", tags);
        }
        q.append_pair("limit", &effective_limit.to_string());
        q.append_pair("page", &page.to_string());
    }

    let bytes = fetch_bytes(state, url.as_str(), None, true).await?;
    parse_danbooru_posts(&bytes)
}

fn parse_danbooru_posts(bytes: &[u8]) -> Result<Vec<Post>, AppError> {
    let raw_posts: Vec<DanbooruRawPost<'_>> = serde_json::from_slice(bytes)
        .map_err(|e| AppError::BadGateway(format!("Failed to decode Danbooru JSON: {e}")))?;

    let mut posts = Vec::with_capacity(raw_posts.len());
    for rp in raw_posts {
        if rp.file_url.is_empty() && rp.large_file_url.is_empty() {
            continue;
        }
        let file_url = if rp.file_url.is_empty() {
            rp.large_file_url
        } else {
            rp.file_url
        };
        posts.push(Post {
            id: rp.id,
            directory: String::new(),
            file_url: file_url.to_owned(),
            preview_url: rp.preview_file_url.to_owned(),
            sample_url: rp.large_file_url.to_owned(),
            matoi_file_url: String::new(),
            matoi_preview_url: String::new(),
            matoi_sample_url: String::new(),
            rating: rp.rating.to_owned(),
            score: rp.score,
            source: rp.source,
            image: String::new(),
            tags: split_tags(&rp.tag_string),
            link: format!("https://danbooru.donmai.us/posts/{}", rp.id),
        });
    }
    Ok(posts)
}

pub async fn complete_danbooru(state: &AppState, query: &str) -> Result<Vec<String>, AppError> {
    complete_tags_json(state, "https://danbooru.donmai.us/tags.json", None, query).await
}

#[derive(Deserialize)]
#[serde(untagged)]
enum E6xxEnvelope {
    Wrapped { posts: Vec<E6xxRawPost> },
    Array(Vec<E6xxRawPost>),
}

#[derive(Deserialize)]
struct E6xxRawPost {
    id: i64,
    #[serde(default)]
    file: E6xxMedia,
    #[serde(default)]
    preview: E6xxMedia,
    #[serde(default)]
    sample: E6xxMedia,
    #[serde(default)]
    files: Option<E6xxFilesV2>,
    #[serde(default)]
    rating: String,
    #[serde(default)]
    score: Option<E6xxScore>,
    #[serde(default)]
    stats: Option<E6xxStatsV2>,
    #[serde(default)]
    sources: Vec<String>,
    #[serde(default)]
    tags: E6xxTagsField,
}

#[derive(Deserialize, Default)]
struct E6xxMedia {
    #[serde(default)]
    url: Option<String>,
}

#[derive(Deserialize, Default)]
struct E6xxFilesV2 {
    #[serde(default)]
    original: Option<E6xxMedia>,
    #[serde(default)]
    preview: Option<E6xxPreviewV2>,
    #[serde(default)]
    sample: Option<E6xxPreviewV2>,
}

#[derive(Deserialize, Default)]
struct E6xxPreviewV2 {
    #[serde(default)]
    jpg: Option<String>,
    #[serde(default)]
    webp: Option<String>,
    #[serde(default)]
    url: Option<String>,
}

impl E6xxPreviewV2 {
    fn best_url(&self) -> Option<String> {
        self.jpg
            .as_ref()
            .or(self.webp.as_ref())
            .or(self.url.as_ref())
            .filter(|s| !s.is_empty())
            .cloned()
    }
}

#[derive(Deserialize, Default)]
struct E6xxScore {
    #[serde(default)]
    total: i64,
}

#[derive(Deserialize, Default)]
struct E6xxStatsV2 {
    #[serde(default)]
    score: E6xxScore,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum E6xxTagsField {
    Flat(Vec<String>),
    Categorized(E6xxTags),
}

impl Default for E6xxTagsField {
    fn default() -> Self {
        Self::Flat(Vec::new())
    }
}

#[derive(Deserialize, Default)]
struct E6xxTags {
    #[serde(default)]
    general: Vec<String>,
    #[serde(default)]
    artist: Vec<String>,
    #[serde(default)]
    character: Vec<String>,
    #[serde(default)]
    copyright: Vec<String>,
    #[serde(default)]
    species: Vec<String>,
    #[serde(default)]
    meta: Vec<String>,
}

pub async fn fetch_e6xx(
    state: &AppState,
    is_e926: bool,
    tags: &str,
    limit: usize,
    page: usize,
) -> Result<Vec<Post>, AppError> {
    let base_domain = if is_e926 { "e926.net" } else { "e621.net" };
    let mut url = Url::parse(&format!("https://{base_domain}/posts.json"))
        .map_err(|e| AppError::Internal(format!("Invalid {base_domain} URL: {e}")))?;

    let effective_limit = if limit == 0 {
        state.cfg.post_rest_return_limit
    } else {
        limit
    };

    {
        let mut q = url.query_pairs_mut();
        if !tags.is_empty() {
            q.append_pair("tags", tags);
        }
        q.append_pair("limit", &effective_limit.to_string());
        q.append_pair("page", &page.to_string());
    }

    let auth = if is_e926 {
        (!state.cfg.e926_api_id.is_empty() && !state.cfg.e926_api_key.is_empty()).then_some((
            state.cfg.e926_api_id.as_str(),
            state.cfg.e926_api_key.as_str(),
        ))
    } else {
        (!state.cfg.e621_api_id.is_empty() && !state.cfg.e621_api_key.is_empty()).then_some((
            state.cfg.e621_api_id.as_str(),
            state.cfg.e621_api_key.as_str(),
        ))
    };

    let bytes = fetch_bytes(state, url.as_str(), auth, true).await?;
    parse_e6xx_posts(&bytes, base_domain)
}

fn parse_e6xx_posts(bytes: &[u8], base_domain: &str) -> Result<Vec<Post>, AppError> {
    let envelope: E6xxEnvelope = serde_json::from_slice(bytes)
        .map_err(|e| AppError::BadGateway(format!("Failed to decode {base_domain} JSON: {e}")))?;
    let raw_posts = match envelope {
        E6xxEnvelope::Wrapped { posts } => posts,
        E6xxEnvelope::Array(posts) => posts,
    };

    let mut posts = Vec::with_capacity(raw_posts.len());
    for rp in raw_posts {
        let v2_file = rp
            .files
            .as_ref()
            .and_then(|f| f.original.as_ref())
            .and_then(|m| m.url.as_ref())
            .cloned()
            .unwrap_or_default();
        let v2_sample = rp
            .files
            .as_ref()
            .and_then(|f| f.sample.as_ref())
            .and_then(E6xxPreviewV2::best_url)
            .unwrap_or_default();
        let v2_preview = rp
            .files
            .as_ref()
            .and_then(|f| f.preview.as_ref())
            .and_then(E6xxPreviewV2::best_url)
            .unwrap_or_default();

        let file = rp.file.url.filter(|s| !s.is_empty()).unwrap_or(v2_file);
        let sample = rp.sample.url.filter(|s| !s.is_empty()).unwrap_or(v2_sample);
        if file.is_empty() && sample.is_empty() {
            continue;
        }
        let final_file = if file.is_empty() {
            sample.clone()
        } else {
            file
        };
        let preview = rp
            .preview
            .url
            .filter(|s| !s.is_empty())
            .unwrap_or(v2_preview);
        let source = rp.sources.into_iter().next().unwrap_or_default();
        let score = rp
            .stats
            .map(|s| s.score.total)
            .or_else(|| rp.score.map(|s| s.total))
            .unwrap_or(0);

        let combined_tags = match rp.tags {
            E6xxTagsField::Flat(list) => list,
            E6xxTagsField::Categorized(t) => {
                let total = t.general.len()
                    + t.artist.len()
                    + t.character.len()
                    + t.copyright.len()
                    + t.species.len()
                    + t.meta.len();
                let mut out = Vec::with_capacity(total);
                out.extend(t.general);
                out.extend(t.artist);
                out.extend(t.character);
                out.extend(t.copyright);
                out.extend(t.species);
                out.extend(t.meta);
                out
            }
        };

        posts.push(Post {
            id: rp.id,
            directory: String::new(),
            file_url: final_file,
            preview_url: preview,
            sample_url: sample,
            matoi_file_url: String::new(),
            matoi_preview_url: String::new(),
            matoi_sample_url: String::new(),
            rating: rp.rating,
            score,
            source,
            image: String::new(),
            tags: combined_tags,
            link: format!("https://{base_domain}/posts/{}", rp.id),
        });
    }

    Ok(posts)
}

pub async fn complete_e6xx(
    state: &AppState,
    is_e926: bool,
    query: &str,
) -> Result<Vec<String>, AppError> {
    let base_domain = if is_e926 { "e926.net" } else { "e621.net" };
    let auth = if is_e926 {
        (!state.cfg.e926_api_id.is_empty() && !state.cfg.e926_api_key.is_empty()).then_some((
            state.cfg.e926_api_id.as_str(),
            state.cfg.e926_api_key.as_str(),
        ))
    } else {
        (!state.cfg.e621_api_id.is_empty() && !state.cfg.e621_api_key.is_empty()).then_some((
            state.cfg.e621_api_id.as_str(),
            state.cfg.e621_api_key.as_str(),
        ))
    };
    complete_tags_json(
        state,
        &format!("https://{base_domain}/tags.json"),
        auth,
        query,
    )
    .await
}

async fn complete_tags_json(
    state: &AppState,
    endpoint: &str,
    auth: Option<(&str, &str)>,
    query: &str,
) -> Result<Vec<String>, AppError> {
    let mut url =
        Url::parse(endpoint).map_err(|e| AppError::Internal(format!("Invalid tags URL: {e}")))?;
    {
        let mut q = url.query_pairs_mut();
        q.append_pair("search[name_matches]", &format!("*{query}*"));
        q.append_pair("search[order]", "count");
        q.append_pair("limit", "15");
    }

    let bytes = fetch_bytes(state, url.as_str(), auth, true).await?;
    let raw: Vec<DanbooruTag<'_>> = serde_json::from_slice(&bytes)
        .map_err(|e| AppError::BadGateway(format!("Failed to parse tags.json: {e}")))?;

    Ok(raw
        .into_iter()
        .filter(|t| !t.name.is_empty())
        .map(|t| t.name.to_owned())
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn danbooru_skips_restricted_posts_and_normalizes() {
        let json = br#"[
            {"id":1,"file_url":"","large_file_url":"","preview_file_url":"","tag_string":"blocked","rating":"s","score":1,"source":""},
            {"id":2,"file_url":"https://cdn.donmai.us/original/ab/cd/test.png","large_file_url":"https://cdn.donmai.us/sample/ab/cd/sample-test.jpg","preview_file_url":"https://cdn.donmai.us/180x180/ab/cd/test.jpg","tag_string":"1girl solo","rating":"s","score":42,"source":"https://pixiv.net/1"}
        ]"#;
        let posts = parse_danbooru_posts(json).unwrap();
        assert_eq!(posts.len(), 1);
        assert_eq!(posts[0].id, 2);
        assert_eq!(posts[0].tags, vec!["1girl", "solo"]);
        assert_eq!(posts[0].link, "https://danbooru.donmai.us/posts/2");
    }

    #[test]
    fn e621_handles_both_legacy_and_v2_schemas() {
        let legacy = br#"{"posts":[
            {"id":99,"file":{"url":"https://static1.e621.net/data/a.png"},"preview":{"url":null},"sample":{"url":"https://static1.e621.net/data/sample/a.jpg"},"rating":"s","score":{"total":15},"sources":["https://example.com/art"],"tags":{"general":["solo"],"artist":["artist_x"],"character":[],"copyright":[],"species":["fox"],"meta":["hi_res"]}}
        ]}"#;
        let posts_legacy = parse_e6xx_posts(legacy, "e621.net").unwrap();
        assert_eq!(posts_legacy.len(), 1);
        assert_eq!(posts_legacy[0].score, 15);
        assert_eq!(
            posts_legacy[0].tags,
            vec!["solo", "artist_x", "fox", "hi_res"]
        );

        let v2 = br#"[{"id":6909050,"files":{"original":{"url":"https://static1.e621.net/data/e7/be/test.png"},"preview":{"jpg":"https://static1.e621.net/data/preview/e7/be/test.jpg"},"sample":{"jpg":"https://static1.e621.net/data/sample/e7/be/test.jpg"}},"rating":"e","stats":{"score":{"total":7}},"sources":["https://example.com/v2"],"tags":["solo","wolf"]}]"#;
        let posts_v2 = parse_e6xx_posts(v2, "e621.net").unwrap();
        assert_eq!(posts_v2.len(), 1);
        assert_eq!(posts_v2[0].score, 7);
        assert_eq!(posts_v2[0].tags, vec!["solo", "wolf"]);
        assert!(posts_v2[0].preview_url.contains("preview"));
    }
}

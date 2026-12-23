use serde::Deserialize;
use url::Url;

use crate::error::AppError;
use crate::models::Post;
use crate::providers::common::{
    deserialize_null_default_string, fetch_bytes, fetch_bytes_optional,
    parse_e6xx_post_tag_categories, split_tags,
};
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
    #[serde(default, deserialize_with = "deserialize_null_default_string")]
    tag_string: String,
    #[serde(default, deserialize_with = "deserialize_null_default_string")]
    tag_string_artist: String,
    #[serde(default, deserialize_with = "deserialize_null_default_string")]
    tag_string_character: String,
    #[serde(default, deserialize_with = "deserialize_null_default_string")]
    tag_string_copyright: String,
    #[serde(default)]
    rating: &'a str,
    #[serde(default)]
    score: i64,
    #[serde(default, deserialize_with = "deserialize_null_default_string")]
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

fn map_danbooru_post(rp: DanbooruRawPost<'_>) -> Option<Post> {
    if rp.file_url.is_empty() && rp.large_file_url.is_empty() {
        return None;
    }
    let file_url = if rp.file_url.is_empty() {
        rp.large_file_url
    } else {
        rp.file_url
    };
    Some(Post {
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
        artists: split_tags(&rp.tag_string_artist),
        characters: split_tags(&rp.tag_string_character),
        copyrights: split_tags(&rp.tag_string_copyright),
        uploader: String::new(),
        link: format!("https://danbooru.donmai.us/posts/{}", rp.id),
    })
}

fn parse_danbooru_posts(bytes: &[u8]) -> Result<Vec<Post>, AppError> {
    let Some(raw_posts) = serde_json::from_slice::<Option<Vec<DanbooruRawPost<'_>>>>(bytes)
        .map_err(|e| AppError::BadGateway(format!("Failed to decode Danbooru JSON: {e}")))?
    else {
        return Ok(Vec::new());
    };

    Ok(raw_posts
        .into_iter()
        .filter_map(map_danbooru_post)
        .collect())
}

pub async fn fetch_danbooru_post(state: &AppState, id: i64) -> Result<Option<Post>, AppError> {
    let mut url = Url::parse(&format!("https://danbooru.donmai.us/posts/{id}.json"))
        .map_err(|e| AppError::Internal(format!("Invalid Danbooru post URL: {e}")))?;
    if !state.cfg.danbooru_api_id.is_empty() && !state.cfg.danbooru_api_key.is_empty() {
        let mut q = url.query_pairs_mut();
        q.append_pair("login", &state.cfg.danbooru_api_id);
        q.append_pair("api_key", &state.cfg.danbooru_api_key);
    }

    let Some(bytes) = fetch_bytes_optional(state, url.as_str(), None, true).await? else {
        return Ok(None);
    };
    let Some(raw) = serde_json::from_slice::<Option<DanbooruRawPost<'_>>>(&bytes)
        .map_err(|e| AppError::BadGateway(format!("Failed to decode Danbooru post JSON: {e}")))?
    else {
        return Ok(None);
    };
    Ok(map_danbooru_post(raw))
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
#[serde(untagged)]
enum E6xxSingleEnvelope {
    Wrapped {
        post: E6xxRawPost,
    },
    Direct(E6xxRawPost),
    WrappedNull {
        #[allow(dead_code)]
        post: serde::de::IgnoredAny,
    },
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
    #[serde(default, deserialize_with = "deserialize_null_default_string")]
    rating: String,
    #[serde(default)]
    score: Option<E6xxScore>,
    #[serde(default)]
    stats: Option<E6xxStatsV2>,
    #[serde(default)]
    sources: Vec<String>,
    #[serde(default, deserialize_with = "deserialize_null_default_string")]
    uploader_name: String,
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
    fn into_best_url(self) -> Option<String> {
        self.jpg
            .filter(|s| !s.is_empty())
            .or_else(|| self.webp.filter(|s| !s.is_empty()))
            .or_else(|| self.url.filter(|s| !s.is_empty()))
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

fn e6xx_auth(state: &AppState, is_e926: bool) -> Option<(&str, &str)> {
    if is_e926 {
        (!state.cfg.e926_api_id.is_empty() && !state.cfg.e926_api_key.is_empty()).then_some((
            state.cfg.e926_api_id.as_str(),
            state.cfg.e926_api_key.as_str(),
        ))
    } else {
        (!state.cfg.e621_api_id.is_empty() && !state.cfg.e621_api_key.is_empty()).then_some((
            state.cfg.e621_api_id.as_str(),
            state.cfg.e621_api_key.as_str(),
        ))
    }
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

    let auth = e6xx_auth(state, is_e926);
    let bytes = fetch_bytes(state, url.as_str(), auth, true).await?;
    parse_e6xx_posts(&bytes, base_domain)
}

fn map_e6xx_post(rp: E6xxRawPost, base_domain: &str) -> Option<Post> {
    let files = rp.files.unwrap_or_default();
    let v2_file = files
        .original
        .and_then(|m| m.url)
        .filter(|s| !s.is_empty())
        .unwrap_or_default();
    let v2_sample = files
        .sample
        .and_then(E6xxPreviewV2::into_best_url)
        .unwrap_or_default();
    let v2_preview = files
        .preview
        .and_then(E6xxPreviewV2::into_best_url)
        .unwrap_or_default();

    let file = rp.file.url.filter(|s| !s.is_empty()).unwrap_or(v2_file);
    let sample = rp.sample.url.filter(|s| !s.is_empty()).unwrap_or(v2_sample);
    if file.is_empty() && sample.is_empty() {
        return None;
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

    let (combined_tags, artists, characters, copyrights) = match rp.tags {
        E6xxTagsField::Flat(list) => (list, Vec::new(), Vec::new(), Vec::new()),
        E6xxTagsField::Categorized(t) => {
            let total = t.general.len()
                + t.artist.len()
                + t.character.len()
                + t.copyright.len()
                + t.species.len()
                + t.meta.len();
            let mut out = Vec::with_capacity(total);
            out.extend(t.general);
            out.extend(t.artist.iter().cloned());
            out.extend(t.character.iter().cloned());
            out.extend(t.copyright.iter().cloned());
            out.extend(t.species);
            out.extend(t.meta);
            (out, t.artist, t.character, t.copyright)
        }
    };

    Some(Post {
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
        artists,
        characters,
        copyrights,
        uploader: rp.uploader_name,
        link: format!("https://{base_domain}/posts/{}", rp.id),
    })
}

fn parse_e6xx_posts(bytes: &[u8], base_domain: &str) -> Result<Vec<Post>, AppError> {
    let Some(envelope) = serde_json::from_slice::<Option<E6xxEnvelope>>(bytes)
        .map_err(|e| AppError::BadGateway(format!("Failed to decode {base_domain} JSON: {e}")))?
    else {
        return Ok(Vec::new());
    };
    let raw_posts = match envelope {
        E6xxEnvelope::Wrapped { posts } => posts,
        E6xxEnvelope::Array(posts) => posts,
    };

    Ok(raw_posts
        .into_iter()
        .filter_map(|rp| map_e6xx_post(rp, base_domain))
        .collect())
}

fn parse_e6xx_single_post(bytes: &[u8], base_domain: &str) -> Result<Option<Post>, AppError> {
    let Some(envelope) = serde_json::from_slice::<Option<E6xxSingleEnvelope>>(bytes)
        .map_err(|e| AppError::BadGateway(format!("Failed to decode {base_domain} post: {e}")))?
    else {
        return Ok(None);
    };
    let raw = match envelope {
        E6xxSingleEnvelope::Wrapped { post } | E6xxSingleEnvelope::Direct(post) => post,
        E6xxSingleEnvelope::WrappedNull { .. } => return Ok(None),
    };
    Ok(map_e6xx_post(raw, base_domain))
}

pub async fn fetch_e6xx_post(
    state: &AppState,
    is_e926: bool,
    id: i64,
) -> Result<Option<Post>, AppError> {
    let base_domain = if is_e926 { "e926.net" } else { "e621.net" };
    let url = format!("https://{base_domain}/posts/{id}.json");
    let auth = e6xx_auth(state, is_e926);

    let Some(bytes) = fetch_bytes_optional(state, &url, auth, true).await? else {
        return Ok(None);
    };
    let Some(mut post) = parse_e6xx_single_post(&bytes, base_domain)? else {
        return Ok(None);
    };

    // Live e621/e926 v2 JSON omits tag categories; best-effort enrich from HTML detail sidebar
    if post.artists.is_empty() && post.characters.is_empty() && post.copyrights.is_empty() {
        let html_url = format!("https://{base_domain}/posts/{id}");
        if let Ok(Some(html_bytes)) = fetch_bytes_optional(state, &html_url, None, false).await {
            let html = String::from_utf8_lossy(&html_bytes);
            let cats = parse_e6xx_post_tag_categories(&html);
            post.artists = cats.artists;
            post.characters = cats.characters;
            post.copyrights = cats.copyrights;
        }
    }

    Ok(Some(post))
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
    let Some(raw) = serde_json::from_slice::<Option<Vec<DanbooruTag<'_>>>>(&bytes)
        .map_err(|e| AppError::BadGateway(format!("Failed to parse tags.json: {e}")))?
    else {
        return Ok(Vec::new());
    };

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
    fn danbooru_skips_restricted_posts_and_normalizes_live_post() {
        assert!(parse_danbooru_posts(b"null").unwrap().is_empty());

        // Real post #12707421 captured from danbooru.donmai.us + banned/gold-gated entry without URLs
        let json = br#"[
            {"id":1,"file_url":"","large_file_url":"","preview_file_url":"","tag_string":"banned_artist","rating":"s","score":1,"source":""},
            {"id":12707421,"file_url":"https://cdn.donmai.us/original/69/f9/69f9b839a7441f7985350a9b8a3ea339.jpg","large_file_url":"https://cdn.donmai.us/sample/69/f9/sample-69f9b839a7441f7985350a9b8a3ea339.jpg","preview_file_url":"https://cdn.donmai.us/180x180/69/f9/69f9b839a7441f7985350a9b8a3ea339.jpg","tag_string":"3girls bang_dream! izawa_natsume yuri","tag_string_artist":"cosmic_(crownclowncosmic)","tag_string_character":"izawa_natsume","tag_string_copyright":"bang_dream!","rating":"g","score":0,"source":"https://bsky.app/profile/did:plc:zphgppdwnfrhb4iunbw4vjav/post/3n3z2tyz5hc2j"}
        ]"#;
        let posts = parse_danbooru_posts(json).unwrap();
        assert_eq!(posts.len(), 1);
        assert_eq!(posts[0].id, 12_707_421);
        assert_eq!(
            posts[0].tags,
            vec!["3girls", "bang_dream!", "izawa_natsume", "yuri"]
        );
        assert_eq!(posts[0].artists, vec!["cosmic_(crownclowncosmic)"]);
        assert_eq!(posts[0].characters, vec!["izawa_natsume"]);
        assert_eq!(posts[0].copyrights, vec!["bang_dream!"]);
        assert_eq!(posts[0].link, "https://danbooru.donmai.us/posts/12707421");
    }

    #[test]
    fn e621_handles_live_v2_and_legacy_schemas() {
        assert!(parse_e6xx_posts(b"null", "e621.net").unwrap().is_empty());

        // Live unauthenticated v2 array payload captured from e621.net (id=6909411)
        let v2 = br#"[{"id":6909411,"files":{"meta":{"md5":"da984c25133ae64da2dde836ecd1b81d","ext":"jpg"},"original":{"width":2420,"height":3048,"url":"https://static1.e621.net/data/da/98/da984c25133ae64da2dde836ecd1b81d.jpg"},"preview":{"width":256,"height":322,"jpg":"https://static1.e621.net/data/preview/da/98/da984c25133ae64da2dde836ecd1b81d.jpg"},"sample":{"width":850,"height":1071,"jpg":"https://static1.e621.net/data/sample/da/98/da984c25133ae64da2dde836ecd1b81d.jpg"}},"rating":"s","stats":{"score":{"up":0,"down":0,"total":0}},"score":null,"sources":[],"tags":["absurd_res","fox","solo"]}]"#;
        let posts_v2 = parse_e6xx_posts(v2, "e621.net").unwrap();
        assert_eq!(posts_v2.len(), 1);
        assert_eq!(posts_v2[0].id, 6_909_411);
        assert_eq!(posts_v2[0].tags, vec!["absurd_res", "fox", "solo"]);
        assert!(
            posts_v2[0]
                .preview_url
                .contains("da984c25133ae64da2dde836ecd1b81d.jpg")
        );

        // Authenticated legacy wrapped object shape (`{"posts":[...]}`)
        let legacy = br#"{"posts":[
            {"id":6909411,"uploader_name":"pleaseletmein","file":{"url":"https://static1.e621.net/data/da/98/da984c25133ae64da2dde836ecd1b81d.jpg"},"preview":{"url":null},"sample":{"url":"https://static1.e621.net/data/sample/da/98/da984c25133ae64da2dde836ecd1b81d.jpg"},"rating":"s","score":{"total":15},"sources":["https://example.com/art"],"tags":{"general":["solo"],"artist":["luck_n3nn"],"character":[],"copyright":[],"species":["fox"],"meta":["hi_res"]}}
        ]}"#;
        let posts_legacy = parse_e6xx_posts(legacy, "e621.net").unwrap();
        assert_eq!(posts_legacy.len(), 1);
        assert_eq!(posts_legacy[0].score, 15);
        assert_eq!(posts_legacy[0].uploader, "pleaseletmein");
        assert_eq!(posts_legacy[0].artists, vec!["luck_n3nn"]);
        assert_eq!(
            posts_legacy[0].tags,
            vec!["solo", "luck_n3nn", "fox", "hi_res"]
        );

        // Live e621 v2 single post JSON (direct object without "post" wrapper)
        let direct_single = br#"{"id":6950818,"files":{"original":{"url":"https://static1.e621.net/data/98/ca/98ca2941918ac3881fbd2705f40a29a5.png"},"preview":{"jpg":"https://static1.e621.net/data/preview/98/ca/98ca2941918ac3881fbd2705f40a29a5.jpg"},"sample":{"jpg":null}},"uploader_name":"Acron","rating":"e","stats":{"score":{"total":5}},"sources":[],"tags":["yuri"]}"#;
        let single_post = parse_e6xx_single_post(direct_single, "e621.net")
            .unwrap()
            .unwrap();
        assert_eq!(single_post.id, 6_950_818);
        assert_eq!(single_post.uploader, "Acron");

        assert!(
            parse_e6xx_single_post(br#"{"post":null}"#, "e621.net")
                .unwrap()
                .is_none()
        );
    }
}

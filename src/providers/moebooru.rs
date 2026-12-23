use std::collections::HashMap;

use serde::Deserialize;
use url::Url;

use crate::error::AppError;
use crate::models::Post;
use crate::providers::ProviderKind;
use crate::providers::common::{
    EiyuuTableMode, deserialize_null_default_string, do_flaresolverr_request, extract_body_text,
    extract_dir_and_image, fetch_bytes, fetch_html_with_fs_fallback, map_rating_standard,
    parse_eiyuu_tags,
};
use crate::state::AppState;

#[derive(Deserialize)]
#[serde(untagged)]
enum MoebooruEnvelope {
    V2 {
        #[serde(default)]
        posts: Vec<MoebooruRawPost>,
        #[serde(default)]
        tags: HashMap<String, String>,
    },
    Array(Vec<MoebooruRawPost>),
}

#[derive(Deserialize)]
struct MoebooruRawPost {
    id: i64,
    #[serde(default)]
    tags: String,
    #[serde(default)]
    file_url: String,
    #[serde(default)]
    preview_url: String,
    #[serde(default)]
    sample_url: String,
    #[serde(default)]
    rating: String,
    #[serde(default)]
    score: i64,
    #[serde(default, deserialize_with = "deserialize_null_default_string")]
    source: String,
    #[serde(default, deserialize_with = "deserialize_null_default_string")]
    author: String,
}

fn host_and_fs(provider: ProviderKind) -> Result<(&'static str, bool), AppError> {
    match provider {
        ProviderKind::Yandere => Ok(("yande.re", false)),
        ProviderKind::KonachanCom => Ok(("konachan.com", true)),
        ProviderKind::KonachanNet => Ok(("konachan.net", true)),
        _ => Err(AppError::Internal(format!(
            "Unsupported Moebooru provider: {}",
            provider.slug()
        ))),
    }
}

async fn fetch_moebooru_query(
    host: &str,
    supports_fs: bool,
    state: &AppState,
    tags: &str,
    limit: usize,
    page: usize,
) -> Result<Vec<Post>, AppError> {
    let mut url = Url::parse(&format!("https://{host}/post.json"))
        .map_err(|e| AppError::Internal(format!("Invalid {host} URL: {e}")))?;
    {
        let mut q = url.query_pairs_mut();
        q.append_pair("tags", tags);
        q.append_pair("limit", &limit.to_string());
        q.append_pair("page", &page.to_string());
        q.append_pair("api_version", "2");
        q.append_pair("include_tags", "1");
    }

    let bytes = match fetch_bytes(state, url.as_str(), None, true).await {
        Ok(b) => b,
        Err(err) => {
            let msg = err.to_string();
            if supports_fs
                && (msg.contains("403") || msg.contains("503"))
                && !state.cfg.flaresolverr_url.is_empty()
            {
                let html = do_flaresolverr_request(state, url.as_str()).await?;
                let json_text = extract_body_text(&html);
                return parse_moebooru_posts(json_text.as_bytes(), host);
            }
            return Err(err);
        }
    };
    parse_moebooru_posts(&bytes, host)
}

pub async fn fetch_moebooru(
    provider: ProviderKind,
    state: &AppState,
    tags: &str,
    limit: usize,
    page: usize,
) -> Result<Vec<Post>, AppError> {
    let (host, supports_fs) = host_and_fs(provider)?;
    fetch_moebooru_query(host, supports_fs, state, tags, limit, page).await
}

pub async fn fetch_moebooru_post(
    provider: ProviderKind,
    state: &AppState,
    id: i64,
) -> Result<Option<Post>, AppError> {
    let (host, supports_fs) = host_and_fs(provider)?;
    let query_tag = format!("id:{id}");
    let mut posts = fetch_moebooru_query(host, supports_fs, state, &query_tag, 1, 1).await?;
    if posts.is_empty() {
        return Ok(None);
    }
    Ok(Some(posts.swap_remove(0)))
}

fn parse_moebooru_posts(bytes: &[u8], host: &str) -> Result<Vec<Post>, AppError> {
    let Some(envelope) = serde_json::from_slice::<Option<MoebooruEnvelope>>(bytes)
        .map_err(|e| AppError::BadGateway(format!("Failed to decode {host} JSON: {e}")))?
    else {
        return Ok(Vec::new());
    };

    let (raw_posts, tag_types) = match envelope {
        MoebooruEnvelope::V2 { posts, tags } => (posts, tags),
        MoebooruEnvelope::Array(posts) => (posts, HashMap::new()),
    };

    Ok(raw_posts
        .into_iter()
        .map(|rp| {
            let (directory, image) = extract_dir_and_image(&rp.file_url);
            let mut tags = Vec::new();
            let mut artists = Vec::new();
            let mut characters = Vec::new();
            let mut copyrights = Vec::new();

            for raw_tag in rp.tags.split_whitespace() {
                tags.push(raw_tag.to_owned());
                if let Some(kind) = tag_types.get(raw_tag) {
                    match kind.as_str() {
                        "artist" => artists.push(raw_tag.to_owned()),
                        "character" => characters.push(raw_tag.to_owned()),
                        "copyright" => copyrights.push(raw_tag.to_owned()),
                        _ => {}
                    }
                }
            }

            Post {
                id: rp.id,
                directory,
                file_url: rp.file_url,
                preview_url: rp.preview_url,
                sample_url: rp.sample_url,
                matoi_file_url: String::new(),
                matoi_preview_url: String::new(),
                matoi_sample_url: String::new(),
                rating: map_rating_standard(&rp.rating),
                score: rp.score,
                source: rp.source,
                image,
                tags,
                artists,
                characters,
                copyrights,
                uploader: rp.author,
                link: format!("https://{host}/post/show/{}", rp.id),
            }
        })
        .collect())
}

pub async fn complete_moebooru(
    provider: ProviderKind,
    state: &AppState,
    query: &str,
) -> Result<Vec<String>, AppError> {
    let (host, supports_fs) = host_and_fs(provider)?;
    let mut url = Url::parse(&format!("https://{host}/tag"))
        .map_err(|e| AppError::Internal(format!("Invalid {host} tag URL: {e}")))?;
    {
        let mut q = url.query_pairs_mut();
        q.append_pair("name", &format!("*{query}*"));
    }

    let html = if supports_fs {
        fetch_html_with_fs_fallback(state, url.as_str()).await?
    } else {
        let bytes = fetch_bytes(state, url.as_str(), None, false).await?;
        String::from_utf8_lossy(&bytes).into_owned()
    };

    Ok(parse_eiyuu_tags(&html, EiyuuTableMode::MoebooruFamily))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moebooru_flaresolverr_pre_unwrap_and_live_yandere_post() {
        assert!(
            parse_moebooru_posts(b"null", "yande.re")
                .unwrap()
                .is_empty()
        );

        // Live yande.re post #1273737 wrapped inside headless Chrome <pre> response
        let live_json = r#"[{"id":1273737,"tags":"denia feet garter haku89 lily_grace naked nipples pointy_ears sigrika thighhighs wuthering_waves yuri","source":"https://haku89.fanbox.cc/posts/13054912","score":33,"md5":"a23b34b2a665d818657b12ec6ebb357a","file_url":"https://files.yande.re/image/a23b34b2a665d818657b12ec6ebb357a/yande.re%201273737%20denia%20yuri.png","preview_url":"https://assets.yande.re/data/preview/a2/3b/a23b34b2a665d818657b12ec6ebb357a.jpg","sample_url":"https://files.yande.re/sample/a23b34b2a665d818657b12ec6ebb357a/yande.re%201273737%20sample.jpg","rating":"e"}]"#;
        let fs_html = format!(
            "<html><head><meta name=\"color-scheme\" content=\"light dark\"></head><body><pre>{live_json}</pre><div class=\"json-formatter-container\"></div></body></html>"
        );
        let json_text = extract_body_text(&fs_html);
        assert!(!json_text.contains("<html>"));
        let posts = parse_moebooru_posts(json_text.as_bytes(), "yande.re").unwrap();
        assert_eq!(posts.len(), 1);
        assert_eq!(posts[0].id, 1_273_737);
        assert_eq!(posts[0].directory, "a23b34b2a665d818657b12ec6ebb357a");
        assert_eq!(posts[0].link, "https://yande.re/post/show/1273737");
        assert_eq!(posts[0].score, 33);

        // Fallback when FlareSolverr returns raw JSON directly without HTML wrapper
        let fallback_text = extract_body_text(live_json);
        assert_eq!(
            parse_moebooru_posts(fallback_text.as_bytes(), "yande.re")
                .unwrap()
                .len(),
            1
        );

        // Error case on invalid payload
        assert!(parse_moebooru_posts(b"<html>Just a moment...</html>", "yande.re").is_err());

        // Live yande.re api_version=2&include_tags=1 single/list payload
        let v2_json = br#"{"posts":[{"id":1273737,"tags":"denia garter haku89 lily_grace wuthering_waves yuri","author":"tagme","source":"","score":33,"file_url":"https://files.yande.re/image/a23b34b2a665d818657b12ec6ebb357a/yande.re%201273737%20denia%20yuri.png","preview_url":"https://assets.yande.re/data/preview/a2/3b/a23b34b2a665d818657b12ec6ebb357a.jpg","sample_url":"https://files.yande.re/sample/a23b34b2a665d818657b12ec6ebb357a/yande.re%201273737%20sample.jpg","rating":"e"}],"tags":{"denia":"character","garter":"general","haku89":"artist","lily_grace":"character","wuthering_waves":"copyright","yuri":"general"}}"#;
        let v2_posts = parse_moebooru_posts(v2_json, "yande.re").unwrap();
        assert_eq!(v2_posts.len(), 1);
        assert_eq!(v2_posts[0].artists, vec!["haku89"]);
        assert_eq!(v2_posts[0].characters, vec!["denia", "lily_grace"]);
        assert_eq!(v2_posts[0].copyrights, vec!["wuthering_waves"]);
        assert_eq!(v2_posts[0].uploader, "tagme");
    }
}

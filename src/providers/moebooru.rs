use serde::Deserialize;
use url::Url;

use crate::error::AppError;
use crate::models::Post;
use crate::providers::ProviderKind;
use crate::providers::common::{
    EiyuuTableMode, do_flaresolverr_request, extract_body_text, extract_dir_and_image, fetch_bytes,
    map_rating_standard, parse_eiyuu_tags, split_tags,
};
use crate::state::AppState;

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
    #[serde(default)]
    source: String,
}

fn host_and_fs(provider: ProviderKind) -> (&'static str, bool) {
    match provider {
        ProviderKind::Yandere => ("yande.re", false),
        ProviderKind::KonachanCom => ("konachan.com", true),
        ProviderKind::KonachanNet => ("konachan.net", true),
        _ => unreachable!("non-Moebooru provider passed to moebooru"),
    }
}

pub async fn fetch_moebooru(
    provider: ProviderKind,
    state: &AppState,
    tags: &str,
    limit: usize,
    page: usize,
) -> Result<Vec<Post>, AppError> {
    let (host, supports_fs) = host_and_fs(provider);
    let mut url = Url::parse(&format!("https://{host}/post.json"))
        .map_err(|e| AppError::Internal(format!("Invalid {host} URL: {e}")))?;
    {
        let mut q = url.query_pairs_mut();
        q.append_pair("tags", tags);
        q.append_pair("limit", &limit.to_string());
        q.append_pair("page", &page.to_string());
    }

    if supports_fs && !state.cfg.flaresolverr_url.is_empty() {
        let html = do_flaresolverr_request(state, url.as_str()).await?;
        let json_text = extract_body_text(&html);
        return parse_moebooru_posts(json_text.as_bytes(), host);
    }

    let bytes = fetch_bytes(state, url.as_str(), None, true).await?;
    parse_moebooru_posts(&bytes, host)
}

fn parse_moebooru_posts(bytes: &[u8], host: &str) -> Result<Vec<Post>, AppError> {
    let raw_posts: Vec<MoebooruRawPost> = serde_json::from_slice(bytes)
        .map_err(|e| AppError::BadGateway(format!("Failed to decode {host} JSON: {e}")))?;

    Ok(raw_posts
        .into_iter()
        .map(|rp| {
            let (directory, image) = extract_dir_and_image(&rp.file_url);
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
                tags: split_tags(&rp.tags),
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
    let (host, supports_fs) = host_and_fs(provider);
    let mut url = Url::parse(&format!("https://{host}/tag"))
        .map_err(|e| AppError::Internal(format!("Invalid {host} tag URL: {e}")))?;
    {
        let mut q = url.query_pairs_mut();
        q.append_pair("name", &format!("*{query}*"));
    }

    let html = if supports_fs && !state.cfg.flaresolverr_url.is_empty() {
        do_flaresolverr_request(state, url.as_str()).await?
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
    fn moebooru_flaresolverr_pre_unwrap_and_post_mapping() {
        let fs_html = concat!(
            "<html><head><title>JSON View</title></head><body>",
            "<div class=\"json-formatter-container\"></div>",
            "<pre style=\"word-wrap: break-word; white-space: pre-wrap;\">",
            r#"[{"id":101,"tags":"landscape clouds","file_url":"https://files.yande.re/image/abcdef/yande.re%20101.png","preview_url":"https://assets.yande.re/data/preview/ab/cd/abcdef.jpg","sample_url":"https://files.yande.re/sample/abcdef/yande.re%20101%20sample.jpg","rating":"s","score":50,"source":"https://example.com/art"}]"#,
            "</pre><div class=\"footer-ads\">tracker</div></body></html>"
        );
        let json_text = extract_body_text(fs_html);
        assert!(!json_text.contains("<html>"));
        let posts = parse_moebooru_posts(json_text.as_bytes(), "yande.re").unwrap();
        assert_eq!(posts.len(), 1);
        assert_eq!(posts[0].directory, "abcdef");
        assert_eq!(posts[0].link, "https://yande.re/post/show/101");

        // Fallback when FlareSolverr returns raw JSON directly without HTML wrapper
        let raw_json = r#"[{"id":102,"tags":"sky","file_url":"https://files.yande.re/image/112233/a.jpg","preview_url":"","sample_url":"","rating":"q","score":3,"source":""}]"#;
        let fallback_text = extract_body_text(raw_json);
        assert_eq!(
            parse_moebooru_posts(fallback_text.as_bytes(), "yande.re")
                .unwrap()
                .len(),
            1
        );

        // Error case on invalid payload
        assert!(parse_moebooru_posts(b"<html>cloudflare block</html>", "yande.re").is_err());
    }
}

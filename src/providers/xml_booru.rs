use serde::Deserialize;
use url::Url;

use crate::error::AppError;
use crate::models::Post;
use crate::providers::ProviderKind;
use crate::providers::common::{
    EiyuuTableMode, extract_dir_and_image, fetch_bytes, fetch_bytes_optional, map_rating_standard,
    parse_booru_post_details, parse_eiyuu_tags, split_tags,
};
use crate::state::AppState;

#[derive(Deserialize)]
struct XmlPosts {
    #[serde(rename = "post", default)]
    posts: Vec<XmlPost>,
}

#[derive(Deserialize)]
struct XmlPost {
    #[serde(rename = "@id", default)]
    id: i64,
    #[serde(rename = "@file_url", default)]
    file_url: String,
    #[serde(rename = "@preview_url", default)]
    preview_url: String,
    #[serde(rename = "@sample_url", default)]
    sample_url: String,
    #[serde(rename = "@tags", default)]
    tags: String,
    #[serde(rename = "@rating", default)]
    rating: String,
    #[serde(rename = "@score", default)]
    score: String,
    #[serde(rename = "@source", default)]
    source: String,
}

fn host_for(provider: ProviderKind) -> Result<&'static str, AppError> {
    match provider {
        ProviderKind::Hypnohub => Ok("hypnohub.net"),
        ProviderKind::Safebooru => Ok("safebooru.org"),
        ProviderKind::Tbib => Ok("tbib.org"),
        ProviderKind::Xbooru => Ok("xbooru.com"),
        _ => Err(AppError::Internal(format!(
            "Unsupported XML booru provider: {}",
            provider.slug()
        ))),
    }
}

pub async fn fetch_xml_booru(
    provider: ProviderKind,
    state: &AppState,
    tags: &str,
    limit: usize,
    page: usize,
) -> Result<Vec<Post>, AppError> {
    let host = host_for(provider)?;
    let mut url = Url::parse(&format!("https://{host}/index.php"))
        .map_err(|e| AppError::Internal(format!("Invalid {host} URL: {e}")))?;
    {
        let mut q = url.query_pairs_mut();
        q.append_pair("page", "dapi");
        q.append_pair("s", "post");
        q.append_pair("q", "index");
        q.append_pair("tags", tags);
        q.append_pair("limit", &limit.to_string());
        q.append_pair("pid", &page.saturating_sub(1).to_string());
    }

    let bytes = fetch_bytes(state, url.as_str(), None, false).await?;
    parse_xml_booru_posts(&bytes, host)
}

pub async fn fetch_xml_booru_post(
    provider: ProviderKind,
    state: &AppState,
    id: i64,
) -> Result<Option<Post>, AppError> {
    let host = host_for(provider)?;
    let mut url = Url::parse(&format!("https://{host}/index.php"))
        .map_err(|e| AppError::Internal(format!("Invalid {host} URL: {e}")))?;
    {
        let mut q = url.query_pairs_mut();
        q.append_pair("page", "dapi");
        q.append_pair("s", "post");
        q.append_pair("q", "index");
        q.append_pair("id", &id.to_string());
    }

    let Some(bytes) = fetch_bytes_optional(state, url.as_str(), None, false).await? else {
        return Ok(None);
    };
    let mut posts = parse_xml_booru_posts(&bytes, host)?;
    if posts.is_empty() {
        return Ok(None);
    }
    let mut post = posts.swap_remove(0);

    let detail_url = format!("https://{host}/index.php?page=post&s=view&id={id}");
    if let Ok(Some(html_bytes)) = fetch_bytes_optional(state, &detail_url, None, false).await {
        let html = String::from_utf8_lossy(&html_bytes);
        let (cats, uploader) = parse_booru_post_details(&html);
        if !cats.artists.is_empty() {
            post.artists = cats.artists;
        }
        if !cats.characters.is_empty() {
            post.characters = cats.characters;
        }
        if !cats.copyrights.is_empty() {
            post.copyrights = cats.copyrights;
        }
        if post.tags.is_empty() && !cats.all_tags.is_empty() {
            post.tags = cats.all_tags;
        }
        if !uploader.is_empty() {
            post.uploader = uploader;
        }
    }

    Ok(Some(post))
}

fn parse_xml_booru_posts(bytes: &[u8], host: &str) -> Result<Vec<Post>, AppError> {
    let xml_str = std::str::from_utf8(bytes)
        .map_err(|e| AppError::BadGateway(format!("Invalid UTF-8 XML from {host}: {e}")))?;
    let parsed: XmlPosts = quick_xml::de::from_str(xml_str)
        .map_err(|e| AppError::BadGateway(format!("Failed to decode {host} XML: {e}")))?;

    Ok(parsed
        .posts
        .into_iter()
        .map(|rp| {
            let score = rp.score.trim().parse::<i64>().unwrap_or(0);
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
                score,
                source: rp.source,
                image,
                tags: split_tags(&rp.tags),
                artists: Vec::new(),
                characters: Vec::new(),
                copyrights: Vec::new(),
                uploader: String::new(),
                link: format!("https://{host}/index.php?page=post&s=view&id={}", rp.id),
            }
        })
        .collect())
}

pub async fn complete_xml_booru(
    provider: ProviderKind,
    state: &AppState,
    query: &str,
) -> Result<Vec<String>, AppError> {
    let host = host_for(provider)?;
    let mut url = Url::parse(&format!("https://{host}/index.php"))
        .map_err(|e| AppError::Internal(format!("Invalid {host} tag URL: {e}")))?;
    {
        let mut q = url.query_pairs_mut();
        q.append_pair("page", "tags");
        q.append_pair("s", "list");
        q.append_pair("tags", &format!("*{query}*"));
        q.append_pair("sort", "desc");
        q.append_pair("order_by", "index_count");
    }

    let bytes = fetch_bytes(state, url.as_str(), None, false).await?;
    let html = String::from_utf8_lossy(&bytes);
    Ok(parse_eiyuu_tags(&html, EiyuuTableMode::GelbooruFamily))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xml_booru_parses_live_tbib_xml_and_empty_posts() {
        let empty = br#"<?xml version="1.0" encoding="UTF-8"?><posts count="0" offset="0"/>"#;
        assert!(parse_xml_booru_posts(empty, "tbib.org").unwrap().is_empty());

        // Live TBIB XML payload captured from tbib.org (id="29041994", empty score="")
        let xml = br#"<?xml version="1.0" encoding="UTF-8"?><posts count="311939" offset="0"><post height="3508" score="" file_url="https://tbib.org/images/4908/6f981beae10ef65afa6fdc3f5dc809b2c7b5e2e5.jpg" parent_id="" sample_url="https://tbib.org/samples/4908/sample_6f981beae10ef65afa6fdc3f5dc809b2c7b5e2e5.jpg" sample_width="850" sample_height="1202" preview_url="https://tbib.org/thumbnails/4908/thumbnail_6f981beae10ef65afa6fdc3f5dc809b2c7b5e2e5.jpg" rating="q" tags=" 2girls absurdres bang_dream! yuri " id="29041994" width="2480" change="1796577935" source=""/></posts>"#;
        let posts = parse_xml_booru_posts(xml, "tbib.org").unwrap();
        assert_eq!(posts.len(), 1);
        assert_eq!(posts[0].id, 29_041_994);
        assert_eq!(posts[0].directory, "4908");
        assert_eq!(
            posts[0].image,
            "6f981beae10ef65afa6fdc3f5dc809b2c7b5e2e5.jpg"
        );
        assert_eq!(posts[0].rating, "q");
        assert_eq!(posts[0].score, 0);
        assert_eq!(
            posts[0].tags,
            vec!["2girls", "absurdres", "bang_dream!", "yuri"]
        );
    }
}

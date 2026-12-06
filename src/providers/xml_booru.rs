use serde::Deserialize;
use url::Url;

use crate::error::AppError;
use crate::models::Post;
use crate::providers::ProviderKind;
use crate::providers::common::{
    EiyuuTableMode, extract_dir_and_image, fetch_bytes, map_rating_standard, parse_eiyuu_tags,
    split_tags,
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

fn host_for(provider: ProviderKind) -> &'static str {
    match provider {
        ProviderKind::Hypnohub => "hypnohub.net",
        ProviderKind::Safebooru => "safebooru.org",
        ProviderKind::Tbib => "tbib.org",
        ProviderKind::Xbooru => "xbooru.com",
        _ => unreachable!("non-XML booru provider passed to xml_booru"),
    }
}

pub async fn fetch_xml_booru(
    provider: ProviderKind,
    state: &AppState,
    tags: &str,
    limit: usize,
    page: usize,
) -> Result<Vec<Post>, AppError> {
    let host = host_for(provider);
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
    let host = host_for(provider);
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
    fn xml_booru_parses_attributes_and_empty_posts() {
        let empty = br#"<?xml version="1.0" encoding="UTF-8"?><posts count="0" offset="0"/>"#;
        assert!(parse_xml_booru_posts(empty, "tbib.org").unwrap().is_empty());

        let xml = br#"<?xml version="1.0" encoding="UTF-8"?>
        <posts count="1" offset="0">
            <post id="555" file_url="https://tbib.org/images/4902/abc123.jpg" preview_url="https://tbib.org/thumbnails/4902/thumbnail_abc123.jpg" sample_url="https://tbib.org/samples/4902/sample_abc123.jpg" tags="1girl sky" rating="s" score="17" source="https://example.com/1"/>
        </posts>"#;
        let posts = parse_xml_booru_posts(xml, "tbib.org").unwrap();
        assert_eq!(posts.len(), 1);
        assert_eq!(posts[0].directory, "4902");
        assert_eq!(posts[0].image, "abc123.jpg");
        assert_eq!(posts[0].score, 17);
        assert_eq!(posts[0].tags, vec!["1girl", "sky"]);
    }
}

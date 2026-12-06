use std::sync::LazyLock;

use scraper::{Html, Selector};
use url::Url;

use crate::error::AppError;
use crate::models::Post;
use crate::providers::common::{fetch_bytes, unescape_eiyuu_tag};
use crate::state::AppState;

static THUMB_SEL: LazyLock<Selector> = LazyLock::new(|| match Selector::parse("div.col.thumb") {
    Ok(s) => s,
    Err(_) => unreachable!("valid static selector"),
});

static IMG_SEL: LazyLock<Selector> = LazyLock::new(|| match Selector::parse("img") {
    Ok(s) => s,
    Err(_) => unreachable!("valid static selector"),
});

pub async fn fetch_realbooru(
    state: &AppState,
    tags: &str,
    limit: usize,
    page: usize,
) -> Result<Vec<Post>, AppError> {
    let mut url = Url::parse("https://realbooru.com/index.php")
        .map_err(|e| AppError::Internal(format!("Invalid Realbooru URL: {e}")))?;
    let pid = page.saturating_sub(1) * 42;
    {
        let mut q = url.query_pairs_mut();
        q.append_pair("page", "post");
        q.append_pair("s", "list");
        q.append_pair("tags", tags);
        q.append_pair("pid", &pid.to_string());
    }

    let bytes = fetch_bytes(state, url.as_str(), None, false).await?;
    let html = String::from_utf8_lossy(&bytes);
    let mut posts = parse_realbooru_html(&html);
    if limit > 0 && posts.len() > limit {
        posts.truncate(limit);
    }
    Ok(posts)
}

fn slice_realbooru_gallery(html: &str) -> &str {
    if let Some(start) = html.find("<div class=\"col thumb\"") {
        let tail = &html[start..];
        if let Some(end) = tail.find("id=\"paginator\"") {
            return &tail[..end];
        }
        return tail;
    }
    html
}

fn parse_realbooru_html(html: &str) -> Vec<Post> {
    let pruned = slice_realbooru_gallery(html);
    let mut posts = extract_realbooru_posts(pruned);
    if posts.is_empty() && pruned.len() < html.len() {
        posts = extract_realbooru_posts(html);
    }
    posts
}

fn extract_realbooru_posts(html: &str) -> Vec<Post> {
    let doc = Html::parse_document(html);
    let mut posts = Vec::new();

    for el in doc.select(&THUMB_SEL) {
        let Some(id_attr) = el.value().attr("id") else {
            continue;
        };
        let Ok(id) = id_attr.trim_start_matches('s').parse::<i64>() else {
            continue;
        };

        let Some(img) = el.select(&IMG_SEL).next() else {
            continue;
        };

        let preview_url = img.value().attr("src").unwrap_or_default().to_owned();
        let tags_str = img.value().attr("title").unwrap_or_default();
        let tags: Vec<String> = tags_str
            .split(',')
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map(|t| t.replace(' ', "_"))
            .collect();

        let file_url =
            preview_url
                .replacen("thumbnails/", "images/", 1)
                .replacen("thumbnail_", "", 1);

        let (directory, image) = if let Ok(parsed) = Url::parse(&file_url) {
            let parts: Vec<&str> = parsed.path().split('/').collect();
            if parts.len() >= 4 {
                (
                    format!("{}/{}", parts[parts.len() - 3], parts[parts.len() - 2]),
                    parts[parts.len() - 1].to_owned(),
                )
            } else if parts.len() >= 3 {
                (
                    parts[parts.len() - 2].to_owned(),
                    parts[parts.len() - 1].to_owned(),
                )
            } else {
                (String::new(), String::new())
            }
        } else {
            (String::new(), String::new())
        };

        posts.push(Post {
            id,
            directory,
            file_url: file_url.clone(),
            preview_url,
            sample_url: file_url,
            matoi_file_url: String::new(),
            matoi_preview_url: String::new(),
            matoi_sample_url: String::new(),
            rating: "q".to_owned(),
            score: 0,
            source: String::new(),
            image,
            tags,
            link: format!("https://realbooru.com/index.php?page=post&s=view&id={id}"),
        });
    }

    posts
}

pub async fn complete_realbooru(state: &AppState, query: &str) -> Result<Vec<String>, AppError> {
    let mut url = Url::parse("https://realbooru.com/index.php")
        .map_err(|e| AppError::Internal(format!("Invalid Realbooru tag URL: {e}")))?;
    {
        let mut q = url.query_pairs_mut();
        q.append_pair("page", "autocomplete");
        q.append_pair("term", query);
    }

    let bytes = fetch_bytes(state, url.as_str(), None, true).await?;
    let Some(raw) = serde_json::from_slice::<Option<Vec<String>>>(&bytes)
        .map_err(|e| AppError::BadGateway(format!("Failed to decode Realbooru tags JSON: {e}")))?
    else {
        return Ok(Vec::new());
    };

    Ok(raw.iter().map(|s| unescape_eiyuu_tag(s)).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn realbooru_parses_live_gallery_dom_and_prunes_paginator() {
        // Trimmed live HTML captured from realbooru.com (post id=1019024 + ad sibling before #paginator)
        let html = concat!(
            "<html><head><title>Realbooru</title></head><body>",
            "<div class=\"items\" style=\"padding: 5px; margin-bottom: 15px; text-align:center;\">",
            "<div class=\"col thumb\" id=\"s1019024\"><a id=\"p1019024\" href=\"https://realbooru.com/index.php?page=post&amp;s=view&amp;id=1019024\">",
            "<img src=\"https://realbooru.com/thumbnails/03/6f/thumbnail_036ffb2d8cf7150a49385c5f663d91d8.jpg\" title=\"3females, 3girls, big breasts, lesbian\" />",
            "</a></div></div>",
            "<div data-cl-spot=\"2072296\" style=\"display: inline; width: 300px; height: 250px; padding: 10px;\"></div>",
            "<div id=\"paginator\"><div class=\"pagination\"><b>1</b> <a href=\"?page=post&amp;s=list&amp;tags=yuri&amp;pid=42\">2</a></div></div></body></html>"
        );
        let pruned = slice_realbooru_gallery(html);
        assert!(pruned.len() < html.len());
        assert!(!pruned.contains("pid=42"));

        let posts = parse_realbooru_html(html);
        assert_eq!(posts.len(), 1);
        assert_eq!(posts[0].id, 1_019_024);
        assert_eq!(posts[0].directory, "03/6f");
        assert_eq!(posts[0].image, "036ffb2d8cf7150a49385c5f663d91d8.jpg");
        assert_eq!(
            posts[0].file_url,
            "https://realbooru.com/images/03/6f/036ffb2d8cf7150a49385c5f663d91d8.jpg"
        );
        assert_eq!(
            posts[0].tags,
            vec!["3females", "3girls", "big_breasts", "lesbian"]
        );

        // Adaptive fallback test: sparse search page where #paginator is absent still extracts posts
        let sparse_html = concat!(
            "<html><body><div class=\"items\">",
            "<div class=\"col thumb\" id=\"s1019024\"><a id=\"p1019024\" href=\"https://realbooru.com/index.php?page=post&amp;s=view&amp;id=1019024\">",
            "<img src=\"https://realbooru.com/thumbnails/03/6f/thumbnail_036ffb2d8cf7150a49385c5f663d91d8.jpg\" title=\"lesbian, yuri\" />",
            "</a></div></div></body></html>"
        );
        let fallback_posts = parse_realbooru_html(sparse_html);
        assert_eq!(fallback_posts.len(), 1);
        assert_eq!(fallback_posts[0].id, 1_019_024);
        assert_eq!(fallback_posts[0].tags, vec!["lesbian", "yuri"]);
    }
}

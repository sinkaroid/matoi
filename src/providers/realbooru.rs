use std::sync::LazyLock;

use scraper::{Html, Selector};
use url::Url;

use crate::error::AppError;
use crate::models::Post;
use crate::providers::common::{
    elem_first, fetch_bytes, fetch_bytes_optional, push_unique, select_all, select_first,
    static_selector, unescape_eiyuu_tag,
};
use crate::state::AppState;

static THUMB_SEL: LazyLock<Option<Selector>> = LazyLock::new(|| static_selector("div.col.thumb"));

static IMG_SEL: LazyLock<Option<Selector>> = LazyLock::new(|| static_selector("img"));

static RB_DETAIL_TAG_SEL: LazyLock<Option<Selector>> =
    LazyLock::new(|| static_selector("a[href*=\"s=list\"][href*=\"tags=\"]"));

static RB_MEDIA_SEL: LazyLock<Option<Selector>> = LazyLock::new(|| {
    static_selector(
        "video source[src*=\"/images/\"], img#image[src], img[src*=\"/images/\"], a[href*=\"/images/\"]",
    )
});

static RB_SCORE_SEL: LazyLock<Option<Selector>> =
    LazyLock::new(|| static_selector("span[id^=\"psc\"]"));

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
    if let Some(start) = html.find("<div class=\"col thumb\"")
        && let Some(tail) = html.get(start..)
    {
        if let Some(end) = tail.find("id=\"paginator\"")
            && let Some(bounded) = tail.get(..end)
        {
            return bounded;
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

    for el in select_all(&doc, &THUMB_SEL) {
        let Some(id_attr) = el.value().attr("id") else {
            continue;
        };
        let Ok(id) = id_attr.trim_start_matches('s').parse::<i64>() else {
            continue;
        };

        let Some(img) = elem_first(&el, &IMG_SEL) else {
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
            let mut segments = parsed.path().rsplit('/');
            match (
                segments.next(),
                segments.next(),
                segments.next(),
                segments.next(),
            ) {
                (Some(p1), Some(p2), Some(p3), Some(_)) => (format!("{p3}/{p2}"), p1.to_owned()),
                (Some(p1), Some(p2), Some(_), None) => (p2.to_owned(), p1.to_owned()),
                _ => (String::new(), String::new()),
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
            artists: Vec::new(),
            characters: Vec::new(),
            copyrights: Vec::new(),
            uploader: String::new(),
            link: format!("https://realbooru.com/index.php?page=post&s=view&id={id}"),
        });
    }

    posts
}

pub async fn fetch_realbooru_post(state: &AppState, id: i64) -> Result<Option<Post>, AppError> {
    let url = format!("https://realbooru.com/index.php?page=post&s=view&id={id}");
    let Some(bytes) = fetch_bytes_optional(state, &url, None, false).await? else {
        return Ok(None);
    };
    let html = String::from_utf8_lossy(&bytes);
    Ok(parse_realbooru_post_html(&html, id))
}

fn normalize_realbooru_media_url(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.starts_with("new/") {
        return String::new();
    }
    let normalized = trimmed.replace("//images/", "/images/");
    if normalized.starts_with("//") {
        format!("https:{normalized}")
    } else if normalized.starts_with('/') {
        format!("https://realbooru.com{normalized}")
    } else {
        normalized
    }
}

fn parse_realbooru_post_html(html: &str, id: i64) -> Option<Post> {
    let doc = Html::parse_document(html);

    let mut file_url = String::new();
    for el in select_all(&doc, &RB_MEDIA_SEL) {
        if let Some(raw) = el.value().attr("src").or_else(|| el.value().attr("href")) {
            let candidate = normalize_realbooru_media_url(raw);
            if candidate.contains("/images/") {
                file_url = candidate;
                break;
            }
        }
    }
    if file_url.is_empty() {
        return None;
    }

    let mut tags = Vec::new();
    let mut artists = Vec::new();
    let mut characters = Vec::new();
    let mut copyrights = Vec::new();

    for link in select_all(&doc, &RB_DETAIL_TAG_SEL) {
        let Some(href) = link.value().attr("href") else {
            continue;
        };
        let Some((_, raw_tag)) = href.split_once("tags=") else {
            continue;
        };
        let tag = unescape_eiyuu_tag(raw_tag.split('&').next().unwrap_or(raw_tag));
        if tag.is_empty() {
            continue;
        }
        let class_attr = link.value().attr("class").unwrap_or_default();
        if class_attr.contains("artist") {
            push_unique(&mut artists, tag.clone());
        } else if class_attr.contains("character") {
            push_unique(&mut characters, tag.clone());
        } else if class_attr.contains("copyright") {
            push_unique(&mut copyrights, tag.clone());
        }
        push_unique(&mut tags, tag);
    }

    let score = select_first(&doc, &RB_SCORE_SEL)
        .map(|el| {
            let text: String = el.text().collect();
            text.trim().parse::<i64>().unwrap_or(0)
        })
        .unwrap_or(0);

    let (directory, image) = if let Ok(parsed) = Url::parse(&file_url) {
        let mut segments = parsed.path().rsplit('/');
        match (
            segments.next(),
            segments.next(),
            segments.next(),
            segments.next(),
        ) {
            (Some(p1), Some(p2), Some(p3), Some(_)) => (format!("{p3}/{p2}"), p1.to_owned()),
            (Some(p1), Some(p2), Some(_), None) => (p2.to_owned(), p1.to_owned()),
            _ => (String::new(), String::new()),
        }
    } else {
        (String::new(), String::new())
    };

    let preview_url = if !directory.is_empty()
        && let Some((stem, _)) = image.rsplit_once('.')
    {
        format!("https://realbooru.com/thumbnails/{directory}/thumbnail_{stem}.jpg")
    } else {
        String::new()
    };

    Some(Post {
        id,
        directory,
        file_url: file_url.clone(),
        preview_url,
        sample_url: file_url,
        matoi_file_url: String::new(),
        matoi_preview_url: String::new(),
        matoi_sample_url: String::new(),
        rating: "q".to_owned(),
        score,
        source: String::new(),
        image,
        tags,
        artists,
        characters,
        copyrights,
        uploader: String::new(),
        link: format!("https://realbooru.com/index.php?page=post&s=view&id={id}"),
    })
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
        assert!(THUMB_SEL.is_some());
        assert!(IMG_SEL.is_some());
        assert!(RB_DETAIL_TAG_SEL.is_some());
        assert!(RB_MEDIA_SEL.is_some());
        assert!(RB_SCORE_SEL.is_some());
    }

    #[test]
    fn realbooru_parses_single_post_detail_html() {
        let html = concat!(
            "<html><body>",
            "<a class=\"copyright\" href=\"index.php?page=post&amp;s=list&amp;tags=christmas\">christmas</a>",
            "<a class=\"tag-type-artist\" href=\"index.php?page=post&amp;s=list&amp;tags=some_artist\">some_artist</a>",
            "<a class=\"tag-type-general\" href=\"index.php?page=post&amp;s=list&amp;tags=yuri\">yuri</a>",
            "<span id=\"psc1019024\">11</span>",
            "<video id=\"gelcomVideoPlayer\"><source src=\"https://realbooru.com//images/03/6f/036ffb2d8cf7150a49385c5f663d91d8.mp4\" type=\"video/mp4\" /></video>",
            "</body></html>"
        );
        let post = parse_realbooru_post_html(html, 1_019_024).unwrap();
        assert_eq!(post.id, 1_019_024);
        assert_eq!(post.score, 11);
        assert_eq!(
            post.file_url,
            "https://realbooru.com/images/03/6f/036ffb2d8cf7150a49385c5f663d91d8.mp4"
        );
        assert_eq!(
            post.preview_url,
            "https://realbooru.com/thumbnails/03/6f/thumbnail_036ffb2d8cf7150a49385c5f663d91d8.jpg"
        );
        assert_eq!(post.copyrights, vec!["christmas"]);
        assert_eq!(post.artists, vec!["some_artist"]);
        assert_eq!(post.tags, vec!["christmas", "some_artist", "yuri"]);
    }
}

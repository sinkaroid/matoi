use std::borrow::Cow;
use std::sync::LazyLock;
use std::time::Duration;

use bytes::Bytes;
use reqwest::header;
use scraper::{ElementRef, Html, Selector};
use serde::{Deserialize, Deserializer, Serialize};
use url::Url;

use crate::error::AppError;
use crate::state::AppState;

/// Compile a static CSS selector into `Option<Selector>` without panicking at runtime.
pub(crate) fn static_selector(selector_str: &'static str) -> Option<Selector> {
    Selector::parse(selector_str).ok()
}

#[inline]
pub(crate) fn select_first<'a>(doc: &'a Html, sel: &Option<Selector>) -> Option<ElementRef<'a>> {
    sel.as_ref().and_then(|s| doc.select(s).next())
}

#[inline]
pub(crate) fn select_all<'a>(
    doc: &'a Html,
    sel: &'a Option<Selector>,
) -> impl Iterator<Item = ElementRef<'a>> {
    sel.iter().flat_map(|s| doc.select(s))
}

#[inline]
pub(crate) fn elem_first<'a>(
    el: &ElementRef<'a>,
    sel: &Option<Selector>,
) -> Option<ElementRef<'a>> {
    sel.as_ref().and_then(|s| el.select(s).next())
}

static HIGHLIGHTABLE_ALL_LINKS: LazyLock<Option<Selector>> =
    LazyLock::new(|| static_selector("table.highlightable a"));

static HIGHLIGHTABLE_COL2_LINKS: LazyLock<Option<Selector>> =
    LazyLock::new(|| static_selector("table.highlightable td:nth-child(2) a"));

static BODY_SEL: LazyLock<Option<Selector>> = LazyLock::new(|| static_selector("body"));

static PRE_SEL: LazyLock<Option<Selector>> = LazyLock::new(|| static_selector("pre"));

static BOORU_SIDEBAR_ITEM_SEL: LazyLock<Option<Selector>> =
    LazyLock::new(|| static_selector("ul#tag-sidebar li"));

static BOORU_SIDEBAR_POST_LINK_SEL: LazyLock<Option<Selector>> =
    LazyLock::new(|| static_selector("a[href*=\"s=list\"][href*=\"tags=\"]"));

static BOORU_PROFILE_LINK_SEL: LazyLock<Option<Selector>> =
    LazyLock::new(|| static_selector("a[href*=\"s=profile\"][href*=\"uname=\"]"));

static E6XX_TAG_ITEM_SEL: LazyLock<Option<Selector>> =
    LazyLock::new(|| static_selector("section#tag-list li[data-category][data-name]"));

#[derive(Debug, Default, Clone)]
pub struct TagCategories {
    pub artists: Vec<String>,
    pub characters: Vec<String>,
    pub copyrights: Vec<String>,
    pub all_tags: Vec<String>,
}

impl TagCategories {
    pub fn is_empty(&self) -> bool {
        self.artists.is_empty()
            && self.characters.is_empty()
            && self.copyrights.is_empty()
            && self.all_tags.is_empty()
    }
}

pub fn push_unique(dst: &mut Vec<String>, tag: String) {
    if !tag.is_empty() && !dst.iter().any(|existing| existing == &tag) {
        dst.push(tag);
    }
}

#[derive(Debug, Clone, Copy)]
pub enum EiyuuTableMode {
    GelbooruFamily, // table.highlightable a, split on "&tags="
    MoebooruFamily, // table.highlightable td:nth-child(2) a, split on "tags="
}

async fn send_upstream_get(
    state: &AppState,
    target_url: &str,
    basic_auth: Option<(&str, &str)>,
    accept_json: bool,
) -> Result<reqwest::Response, AppError> {
    state
        .send_with_direct_fallback(|client| {
            let mut req = client.get(target_url).timeout(Duration::from_secs(15));
            if !state.cfg.user_agent.is_empty() {
                req = req.header(header::USER_AGENT, &state.cfg.user_agent);
            }
            if accept_json {
                req = req.header(header::ACCEPT, "application/json");
            }
            if let Some((user, pass)) = basic_auth {
                req = req.basic_auth(user, Some(pass));
            }
            req
        })
        .await
        .map_err(|e| AppError::BadGateway(format!("Upstream request failed: {e}")))
}

pub async fn fetch_bytes(
    state: &AppState,
    target_url: &str,
    basic_auth: Option<(&str, &str)>,
    accept_json: bool,
) -> Result<Bytes, AppError> {
    let resp = send_upstream_get(state, target_url, basic_auth, accept_json).await?;
    let status = resp.status();
    if !status.is_success() {
        return Err(AppError::BadGateway(format!(
            "Unexpected status code from upstream: {}",
            status.as_u16()
        )));
    }

    resp.bytes()
        .await
        .map_err(|e| AppError::BadGateway(format!("Failed reading upstream body: {e}")))
}

pub async fn fetch_bytes_optional(
    state: &AppState,
    target_url: &str,
    basic_auth: Option<(&str, &str)>,
    accept_json: bool,
) -> Result<Option<Bytes>, AppError> {
    let resp = send_upstream_get(state, target_url, basic_auth, accept_json).await?;
    let status = resp.status();
    if status == reqwest::StatusCode::NOT_FOUND || status == reqwest::StatusCode::GONE {
        return Ok(None);
    }
    if !status.is_success() {
        return Err(AppError::BadGateway(format!(
            "Unexpected status code from upstream: {}",
            status.as_u16()
        )));
    }

    resp.bytes()
        .await
        .map(Some)
        .map_err(|e| AppError::BadGateway(format!("Failed reading upstream body: {e}")))
}

pub async fn fetch_html_with_fs_fallback(
    state: &AppState,
    target_url: &str,
) -> Result<String, AppError> {
    match fetch_bytes(state, target_url, None, false).await {
        Ok(bytes) => Ok(String::from_utf8_lossy(&bytes).into_owned()),
        Err(err) => {
            let msg = err.to_string();
            let is_waf_block = msg.contains("403") || msg.contains("503");
            if is_waf_block && !state.cfg.flaresolverr_url.is_empty() {
                return do_flaresolverr_request(state, target_url).await;
            }
            Err(err)
        }
    }
}

#[derive(Serialize)]
struct FlareSolverrPayload<'a> {
    cmd: &'static str,
    url: &'a str,
    #[serde(rename = "maxTimeout")]
    max_timeout: u64,
}

#[derive(Deserialize)]
struct FlareSolverrResponse {
    status: String,
    #[serde(default)]
    message: String,
    solution: FlareSolverrSolution,
}

#[derive(Deserialize)]
struct FlareSolverrSolution {
    #[serde(default)]
    response: String,
    #[serde(default)]
    status: u16,
}

pub async fn do_flaresolverr_request(
    state: &AppState,
    target_url: &str,
) -> Result<String, AppError> {
    let payload = FlareSolverrPayload {
        cmd: "request.get",
        url: target_url,
        max_timeout: 60_000,
    };

    let resp = state
        .http
        .post(&state.cfg.flaresolverr_url)
        .timeout(Duration::from_secs(65))
        .json(&payload)
        .send()
        .await
        .map_err(|e| AppError::BadGateway(format!("FlareSolverr request failed: {e}")))?;

    if !resp.status().is_success() {
        return Err(AppError::BadGateway(format!(
            "FlareSolverr returned status {}",
            resp.status().as_u16()
        )));
    }

    let fs_resp: FlareSolverrResponse = resp
        .json()
        .await
        .map_err(|e| AppError::BadGateway(format!("Failed to decode FlareSolverr JSON: {e}")))?;

    if fs_resp.status != "ok" {
        return Err(AppError::BadGateway(format!(
            "FlareSolverr failed to solve: {}",
            fs_resp.message
        )));
    }

    if fs_resp.solution.status != 200 {
        return Err(AppError::BadGateway(format!(
            "Upstream returned status {} via FlareSolverr",
            fs_resp.solution.status
        )));
    }

    Ok(fs_resp.solution.response)
}

pub fn extract_body_text(html: &str) -> String {
    let doc = Html::parse_document(html);
    if let Some(pre) = select_first(&doc, &PRE_SEL) {
        let text: String = pre.text().collect();
        if !text.trim().is_empty() {
            return text;
        }
    }
    if let Some(body) = select_first(&doc, &BODY_SEL) {
        let text: String = body.text().collect();
        if !text.trim().is_empty() {
            return text;
        }
    }
    html.to_owned()
}

pub fn slice_highlightable_table(html: &str) -> &str {
    if let Some(marker) = html.find("class=\"highlightable\"")
        && let Some(prefix) = html.get(..marker)
        && let Some(start) = prefix.rfind("<table")
        && let Some(tail) = html.get(start..)
    {
        if let Some(end_rel) = tail.find("</table>")
            && let Some(bounded) = tail.get(..end_rel.saturating_add("</table>".len()))
        {
            return bounded;
        }
        return tail;
    }
    html
}

pub fn parse_eiyuu_tags(html: &str, mode: EiyuuTableMode) -> Vec<String> {
    let pruned = slice_highlightable_table(html);
    let mut tags = extract_eiyuu_tags_from_slice(pruned, mode);

    // Self-healing fallback when pre-parse slice did not capture the target table
    if tags.is_empty() && pruned.len() < html.len() {
        tags = extract_eiyuu_tags_from_slice(html, mode);
    }

    tags
}

fn extract_eiyuu_tags_from_slice(html: &str, mode: EiyuuTableMode) -> Vec<String> {
    let doc = Html::parse_document(html);
    let (selector, marker) = match mode {
        EiyuuTableMode::GelbooruFamily => (&*HIGHLIGHTABLE_ALL_LINKS, "&tags="),
        EiyuuTableMode::MoebooruFamily => (&*HIGHLIGHTABLE_COL2_LINKS, "tags="),
    };

    let mut tags = Vec::new();
    for el in select_all(&doc, selector) {
        let Some(href) = el.value().attr("href") else {
            continue;
        };
        if let Some((_, tail)) = href.split_once(marker) {
            let decoded = unescape_eiyuu_tag(tail);
            tags.push(decoded);
        }
    }
    tags
}

pub fn query_unescape(input: &str) -> String {
    let mut bytes = Vec::with_capacity(input.len());
    let raw = input.as_bytes();
    let mut i = 0;
    while let Some(&b) = raw.get(i) {
        match b {
            b'+' => {
                bytes.push(b' ');
                i += 1;
            }
            b'%' => {
                if let (Some(&b1), Some(&b2)) = (raw.get(i + 1), raw.get(i + 2))
                    && let (Some(h), Some(l)) = (hex_val(b1), hex_val(b2))
                {
                    bytes.push((h << 4) | l);
                    i += 3;
                } else {
                    bytes.push(b);
                    i += 1;
                }
            }
            other => {
                bytes.push(other);
                i += 1;
            }
        }
    }
    String::from_utf8(bytes).unwrap_or_else(|_| input.to_owned())
}

const fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

pub fn unescape_eiyuu_tag(raw: &str) -> String {
    let url_decoded = query_unescape(raw);
    html_escape::decode_html_entities(&url_decoded).into_owned()
}

pub fn extract_dir_and_image(file_url: &str) -> (String, String) {
    let Ok(parsed) = Url::parse(file_url) else {
        return (String::new(), String::new());
    };
    let mut segments = parsed.path().rsplit('/');
    if let (Some(image), Some(directory), Some(_)) =
        (segments.next(), segments.next(), segments.next())
    {
        (directory.to_owned(), image.to_owned())
    } else {
        (String::new(), String::new())
    }
}

pub fn map_rating_standard(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "explicit" | "e" => "e".to_owned(),
        "questionable" | "q" => "q".to_owned(),
        _ => "s".to_owned(),
    }
}

pub fn split_tags(raw: &str) -> Vec<String> {
    raw.split_whitespace().map(str::to_owned).collect()
}

fn slice_tag_block<'a>(html: &'a str, start_marker: &str, end_marker: &str) -> &'a str {
    if let Some(start) = html.find(start_marker)
        && let Some(tail) = html.get(start..)
    {
        if let Some(end_rel) = tail.find(end_marker)
            && let Some(bounded) = tail.get(..end_rel.saturating_add(end_marker.len()))
        {
            return bounded;
        }
        return tail;
    }
    html
}

/// Parses Danbooru/Gelbooru-family `ul#tag-sidebar` HTML and optional `uname=` profile uploader link.
pub fn parse_booru_post_details(html: &str) -> (TagCategories, String) {
    let pruned = slice_tag_block(html, "<ul id=\"tag-sidebar\"", "</ul>");
    let mut cats = extract_booru_sidebar_categories(pruned);
    if cats.is_empty() && pruned.len() < html.len() {
        cats = extract_booru_sidebar_categories(html);
    }

    let uploader = extract_booru_uploader(html);
    (cats, uploader)
}

fn extract_booru_sidebar_categories(html: &str) -> TagCategories {
    let doc = Html::parse_document(html);
    let mut cats = TagCategories::default();

    for li in select_all(&doc, &BOORU_SIDEBAR_ITEM_SEL) {
        let class_attr = li.value().attr("class").unwrap_or_default();
        let Some(link) = elem_first(&li, &BOORU_SIDEBAR_POST_LINK_SEL) else {
            continue;
        };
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

        if class_attr.contains("tag-type-artist") {
            push_unique(&mut cats.artists, tag.clone());
        } else if class_attr.contains("tag-type-character") {
            push_unique(&mut cats.characters, tag.clone());
        } else if class_attr.contains("tag-type-copyright") {
            push_unique(&mut cats.copyrights, tag.clone());
        }
        push_unique(&mut cats.all_tags, tag);
    }

    cats
}

fn extract_booru_uploader(html: &str) -> String {
    let pruned = slice_tag_block(html, "Statistics", "</ul>");
    let uploader = extract_uploader_from_slice(pruned);
    if uploader.is_empty() && pruned.len() < html.len() {
        return extract_uploader_from_slice(html);
    }
    uploader
}

fn extract_uploader_from_slice(html: &str) -> String {
    let doc = Html::parse_document(html);
    let Some(el) = select_first(&doc, &BOORU_PROFILE_LINK_SEL) else {
        return String::new();
    };
    let text: String = el.text().collect();
    let trimmed = text.trim();
    if !trimmed.is_empty() {
        return trimmed.to_owned();
    }
    el.value()
        .attr("href")
        .and_then(|h| h.split_once("uname="))
        .map(|(_, u)| unescape_eiyuu_tag(u.split('&').next().unwrap_or(u)))
        .unwrap_or_default()
}

/// Parses e621/e926 HTML `<section id="tag-list">` entries into categorized tag lists.
pub fn parse_e6xx_post_tag_categories(html: &str) -> TagCategories {
    let pruned = slice_tag_block(html, "<section id=\"tag-list\"", "</section>");
    let mut cats = extract_e6xx_tag_categories(pruned);
    if cats.is_empty() && pruned.len() < html.len() {
        cats = extract_e6xx_tag_categories(html);
    }
    cats
}

fn extract_e6xx_tag_categories(html: &str) -> TagCategories {
    let doc = Html::parse_document(html);
    let mut cats = TagCategories::default();

    for li in select_all(&doc, &E6XX_TAG_ITEM_SEL) {
        let Some(cat) = li.value().attr("data-category") else {
            continue;
        };
        let Some(name) = li.value().attr("data-name") else {
            continue;
        };
        let tag = name.trim().to_owned();
        if tag.is_empty() {
            continue;
        }
        match cat {
            "artist" => push_unique(&mut cats.artists, tag.clone()),
            "character" => push_unique(&mut cats.characters, tag.clone()),
            "copyright" => push_unique(&mut cats.copyrights, tag.clone()),
            _ => {}
        }
        push_unique(&mut cats.all_tags, tag);
    }

    cats
}

pub fn deserialize_string_or_int<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum StringOrInt<'a> {
        Str(Cow<'a, str>),
        Int(i64),
        UInt(u64),
        Null,
    }

    match Option::<StringOrInt<'_>>::deserialize(deserializer)? {
        Some(StringOrInt::Str(s)) => Ok(s.into_owned()),
        Some(StringOrInt::Int(v)) => Ok(v.to_string()),
        Some(StringOrInt::UInt(v)) => Ok(v.to_string()),
        Some(StringOrInt::Null) | None => Ok(String::new()),
    }
}

pub fn deserialize_null_default_string<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: Deserializer<'de>,
{
    Ok(Option::<String>::deserialize(deserializer)?.unwrap_or_default())
}

pub fn deserialize_i64_flexible<'de, D>(deserializer: D) -> Result<i64, D::Error>
where
    D: Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum NumOrStr<'a> {
        Int(i64),
        Str(Cow<'a, str>),
        Null,
    }

    match Option::<NumOrStr<'_>>::deserialize(deserializer)? {
        Some(NumOrStr::Int(v)) => Ok(v),
        Some(NumOrStr::Str(s)) => Ok(s.trim().parse::<i64>().unwrap_or(0)),
        Some(NumOrStr::Null) | None => Ok(0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn eiyuu_parses_real_tbib_and_yandere_highlightable_tables() {
        // Trimmed live HTML captured from tbib.org tag search (`<form>`, `table.highlightable`, `#paginator`, beacon script)
        let tbib_html = concat!(
            "<html><head><title>Tags</title></head><body>",
            "<div><form><table><tbody><tr><td><select><option value=\"index_count\">Total Count</option></select></td></tr></tbody></table></form></div>",
            "<table class=\"highlightable\" width=\"100%\"><tr style=\"background: #006ffa;\"><th width=\"8%\">Posts</th><th width=\"45%\">Name</th><th width=\"47%\">Type</th></tr>",
            "<tr><td>10069</td><td><span class=\"tag-type-general\"><a href=\"index.php?page=post&amp;s=list&amp;tags=jeanne_d%27arc_alter_%28fate%29\">jeanne_d'arc_alter_(fate)</a></span></td><td>general (<a href=\"index.php?page=tags&amp;s=edit&amp;tag=jeanne_d%27arc_alter_%28fate%29\">edit</a>)</td></tr>",
            "</table><div id=\"paginator\"><div class=\"pagination\"></div></div>",
            "<script type=\"module\" src=\"https://static.cloudflareinsights.com/beacon.min.js\"></script></body></html>"
        );

        let pruned = slice_highlightable_table(tbib_html);
        assert!(pruned.len() < tbib_html.len());
        assert!(!pruned.contains("cloudflareinsights"));

        let tags = parse_eiyuu_tags(tbib_html, EiyuuTableMode::GelbooruFamily);
        assert_eq!(tags, vec!["jeanne_d'arc_alter_(fate)"]);

        // Trimmed live HTML captured from yande.re (`/wiki/show` anchor alongside `/post?tags=` + `#paginator`)
        let yandere_html = concat!(
            "<html><body><div><form><table><tfoot><tr><td><input type=\"submit\" /></td></tr></tfoot></table></form></div>",
            "<table width=\"100%\" class=\"highlightable\"><tbody><tr class=\"even\">",
            "<td align=\"right\">3380</td>",
            "<td class=\"tag-type-character\"><a href=\"/wiki/show?title=jeanne_d%27arc\">?</a> <a href=\"/post?tags=jeanne_d%27arc\">jeanne_d&#39;arc</a></td>",
            "<td>character</td><td width=\"60px\"><a href=\"/tag/edit/78048\">Edit</a></td>",
            "</tr></tbody></table>",
            "<div id=\"paginator\"><div class=\"pagination\"><a href=\"/tag?page=2\">2</a></div></div></body></html>"
        );
        let moe_pruned = slice_highlightable_table(yandere_html);
        assert!(moe_pruned.len() < yandere_html.len());
        assert!(!moe_pruned.contains("page=2"));
        let moe_tags = parse_eiyuu_tags(yandere_html, EiyuuTableMode::MoebooruFamily);
        assert_eq!(moe_tags, vec!["jeanne_d'arc"]);

        // Adaptive self-healing fallback when pre-parse slice lands on a premature marker
        // and multi-byte UTF-8 comment sits outside the target table.
        let truncated_marker_html = concat!(
            "<html><body><!-- 日本語テスト -->",
            "<div class=\"highlightable\">noise without table</div>",
            "<table class=\"highlightable\"><tr><td>10</td>",
            "<td><a href=\"index.php?page=post&amp;s=list&amp;tags=atelier_sophie\">atelier_sophie</a></td>",
            "<td>general</td></tr></table></body></html>"
        );
        let fallback_tags = parse_eiyuu_tags(truncated_marker_html, EiyuuTableMode::GelbooruFamily);
        assert_eq!(fallback_tags, vec!["atelier_sophie"]);
        assert!(HIGHLIGHTABLE_ALL_LINKS.is_some());
        assert!(HIGHLIGHTABLE_COL2_LINKS.is_some());
        assert!(BODY_SEL.is_some());
        assert!(PRE_SEL.is_some());
        assert!(BOORU_SIDEBAR_ITEM_SEL.is_some());
        assert!(BOORU_SIDEBAR_POST_LINK_SEL.is_some());
        assert!(BOORU_PROFILE_LINK_SEL.is_some());
        assert!(E6XX_TAG_ITEM_SEL.is_some());
    }

    #[test]
    fn parses_live_booru_sidebar_and_e621_tag_list_html() {
        let safebooru_detail = concat!(
            "<html><body><ul id=\"tag-sidebar\">",
            "<li class=\"tag-type-copyright tag\"><a href=\"index.php?page=wiki\">?</a> <a href=\"index.php?page=post&amp;s=list&amp;tags=bang_dream%21\">bang_dream!</a></li>",
            "<li class=\"tag-type-character tag\"><a href=\"index.php?page=post&amp;s=list&amp;tags=maple_%28bofuri%29\">maple_(bofuri)</a></li>",
            "<li class=\"tag-type-artist tag\"><a href=\"index.php?page=post&amp;s=list&amp;tags=shieol1\">shieol1</a></li>",
            "<li class=\"tag-type-general tag\"><a href=\"index.php?page=post&amp;s=list&amp;tags=2girls\">2girls</a></li>",
            "</ul><h5>Statistics</h5><ul><li>Posted: 2026-12-23<br /> by <a href=\"index.php?page=account&amp;s=profile&amp;uname=danbooru\">danbooru</a></li></ul></body></html>"
        );
        let (cats, uploader) = parse_booru_post_details(safebooru_detail);
        assert_eq!(cats.artists, vec!["shieol1"]);
        assert_eq!(cats.characters, vec!["maple_(bofuri)"]);
        assert_eq!(cats.copyrights, vec!["bang_dream!"]);
        assert_eq!(
            cats.all_tags,
            vec!["bang_dream!", "maple_(bofuri)", "shieol1", "2girls"]
        );
        assert_eq!(uploader, "danbooru");

        let e621_html = concat!(
            "<html><body><section id=\"tag-list\">",
            "<li class=\"tag-list-item tag-artist\" data-name=\"luck_m3nn\" data-category=\"artist\"></li>",
            "<li class=\"tag-list-item tag-character\" data-name=\"renamon\" data-category=\"character\"></li>",
            "<li class=\"tag-list-item tag-copyright\" data-name=\"digimon\" data-category=\"copyright\"></li>",
            "<li class=\"tag-list-item tag-general\" data-name=\"solo\" data-category=\"general\"></li>",
            "</section></body></html>"
        );
        let e6_cats = parse_e6xx_post_tag_categories(e621_html);
        assert_eq!(e6_cats.artists, vec!["luck_m3nn"]);
        assert_eq!(e6_cats.characters, vec!["renamon"]);
        assert_eq!(e6_cats.copyrights, vec!["digimon"]);
        assert_eq!(
            e6_cats.all_tags,
            vec!["luck_m3nn", "renamon", "digimon", "solo"]
        );
    }
}

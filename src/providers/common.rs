use std::borrow::Cow;
use std::sync::LazyLock;
use std::time::Duration;

use bytes::Bytes;
use reqwest::header;
use scraper::{Html, Selector};
use serde::{Deserialize, Deserializer, Serialize};
use url::Url;

use crate::error::AppError;
use crate::state::AppState;

static HIGHLIGHTABLE_ALL_LINKS: LazyLock<Selector> =
    LazyLock::new(|| match Selector::parse("table.highlightable a") {
        Ok(s) => s,
        Err(_) => unreachable!("valid static selector"),
    });

static HIGHLIGHTABLE_COL2_LINKS: LazyLock<Selector> =
    LazyLock::new(
        || match Selector::parse("table.highlightable td:nth-child(2) a") {
            Ok(s) => s,
            Err(_) => unreachable!("valid static selector"),
        },
    );

static BODY_SEL: LazyLock<Selector> = LazyLock::new(|| match Selector::parse("body") {
    Ok(s) => s,
    Err(_) => unreachable!("valid static selector"),
});

static PRE_SEL: LazyLock<Selector> = LazyLock::new(|| match Selector::parse("pre") {
    Ok(s) => s,
    Err(_) => unreachable!("valid static selector"),
});

#[derive(Debug, Clone, Copy)]
pub enum EiyuuTableMode {
    GelbooruFamily, // table.highlightable a, split on "&tags="
    MoebooruFamily, // table.highlightable td:nth-child(2) a, split on "tags="
}

pub async fn fetch_bytes(
    state: &AppState,
    target_url: &str,
    basic_auth: Option<(&str, &str)>,
    accept_json: bool,
) -> Result<Bytes, AppError> {
    let resp = state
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
        .map_err(|e| AppError::BadGateway(format!("Upstream request failed: {e}")))?;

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
    if let Some(pre) = doc.select(&PRE_SEL).next() {
        let text: String = pre.text().collect();
        if !text.trim().is_empty() {
            return text;
        }
    }
    if let Some(body) = doc.select(&BODY_SEL).next() {
        let text: String = body.text().collect();
        if !text.trim().is_empty() {
            return text;
        }
    }
    html.to_owned()
}

pub fn slice_highlightable_table(html: &str) -> &str {
    if let Some(marker) = html.find("class=\"highlightable\"")
        && let Some(start) = html[..marker].rfind("<table")
    {
        let tail = &html[start..];
        if let Some(end_rel) = tail.find("</table>") {
            return &tail[..end_rel + "</table>".len()];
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
    for el in doc.select(selector) {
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
    while i < raw.len() {
        match raw[i] {
            b'+' => {
                bytes.push(b' ');
                i += 1;
            }
            b'%' if i + 2 < raw.len() => {
                if let (Some(h), Some(l)) = (hex_val(raw[i + 1]), hex_val(raw[i + 2])) {
                    bytes.push((h << 4) | l);
                    i += 3;
                } else {
                    bytes.push(raw[i]);
                    i += 1;
                }
            }
            b => {
                bytes.push(b);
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
    let parts: Vec<&str> = parsed.path().split('/').collect();
    if parts.len() >= 3 {
        let image = parts[parts.len() - 1].to_owned();
        let directory = parts[parts.len() - 2].to_owned();
        (directory, image)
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
    }
}

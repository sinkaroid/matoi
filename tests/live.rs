//! Live integration and upstream diagnostic tests ported from legacy `./dev_tools`.
//! All tests are `#[ignore]` so offline `cargo test --locked` stays fast and deterministic.
//! Run individual tests with `cargo <alias>` (see `.cargo/config.toml`) or
//! `cargo test --test live -- --ignored --nocapture`.

use std::env;
use std::time::Duration;

use deadpool_redis::redis;
use deadpool_redis::{Config as RedisConfig, Runtime};
use reqwest::Client;
use scraper::{Html, Selector};
use serde_json::{Value, json};

const PROVIDERS: &[&str] = &[
    "rule34",
    "danbooru",
    "gelbooru",
    "tbib",
    "xbooru",
    "hypnohub",
    "safebooru",
    "yandere",
    "konachan_com",
    "konachan_net",
    "e621",
    "e926",
    "furbooru",
    "derpibooru",
    "realbooru",
];

fn load_env() {
    let _ = dotenvy::dotenv();
}

fn env_or(key: &str, default: &str) -> String {
    env::var(key)
        .ok()
        .map(|v| v.trim().to_owned())
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| default.to_owned())
}

fn live_client(timeout_secs: u64, insecure_tls: bool) -> Client {
    Client::builder()
        .timeout(Duration::from_secs(timeout_secs))
        .danger_accept_invalid_certs(insecure_tls)
        .user_agent(format!(
            "matoi-live-test/{} Rust/{}",
            env!("CARGO_PKG_VERSION"),
            env!("CARGO_PKG_RUST_VERSION")
        ))
        .build()
        .unwrap_or_else(|e| panic!("failed to build reqwest client: {e}"))
}

fn matoi_base_and_key() -> (String, String) {
    load_env();
    let port = env_or("MATOI_PORT", "3000");
    let base = env_or("MATOI_LIVE_URL", &format!("http://127.0.0.1:{port}"));
    let key = env_or("MATOI_API_KEY", "matoi");
    (base.trim_end_matches('/').to_owned(), key)
}

#[tokio::test]
#[ignore = "hits local Redis and executes FLUSHALL"]
async fn flush_cache() {
    load_env();
    let redis_url = env_or("MATOI_REDIS_URL", "redis://127.0.0.1:6379/0");
    let cfg = RedisConfig::from_url(&redis_url);
    let pool = cfg
        .create_pool(Some(Runtime::Tokio1))
        .unwrap_or_else(|e| panic!("failed to create Redis pool: {e}"));
    let mut conn = pool
        .get()
        .await
        .unwrap_or_else(|e| panic!("failed to connect Redis: {e}"));

    redis::cmd("FLUSHALL")
        .query_async::<()>(&mut conn)
        .await
        .unwrap_or_else(|e| panic!("FLUSHALL failed: {e}"));
    println!("Redis Cache Flushed Successfully!");
}

#[tokio::test]
#[ignore = "hits running Matoi server across all 15 providers (REST, media proxy, completion, GraphQL)"]
async fn test_matoi() {
    let (base_url, api_key) = matoi_base_and_key();
    let client = live_client(30, false);

    let mut passed = Vec::new();
    let mut skipped = Vec::new();
    let mut failed = Vec::new();

    for &provider in PROVIDERS {
        match check_provider_live(&client, &base_url, &api_key, provider).await {
            Ok(Some(skip_reason)) => {
                println!("[{provider}] SKIP: {skip_reason}");
                skipped.push((provider, skip_reason));
            }
            Ok(None) => {
                println!("[{provider}] PASS");
                passed.push(provider);
            }
            Err(err) => {
                eprintln!("[{provider}] FAIL: {err}");
                failed.push((provider, err));
            }
        }
    }

    println!(
        "\n=== test_matoi summary: {} passed, {} skipped, {} failed ===",
        passed.len(),
        skipped.len(),
        failed.len()
    );
    for (p, err) in &failed {
        eprintln!("  FAIL [{p}]: {err}");
    }

    assert!(
        failed.is_empty(),
        "{} provider(s) failed in test_matoi",
        failed.len()
    );
}

async fn check_provider_live(
    client: &Client,
    base_url: &str,
    api_key: &str,
    provider: &str,
) -> Result<Option<String>, String> {
    let mut active_tag = None;
    let mut first_posts: Option<Vec<Value>> = None;

    for tag in ["yuri", "1girl", "bikini"] {
        let url = format!("{base_url}/api/{provider}/posts?tags={tag}&page=1&limit=3");
        let resp = client
            .get(&url)
            .bearer_auth(api_key)
            .send()
            .await
            .map_err(|e| format!("REST request failed: {e}"))?;
        let status = resp.status();

        if status.is_success() {
            let body: Value = resp
                .json()
                .await
                .map_err(|e| format!("invalid JSON: {e}"))?;
            if let Some(arr) = body.get("posts").and_then(Value::as_array)
                && !arr.is_empty()
            {
                active_tag = Some(tag);
                first_posts = Some(arr.clone());
                break;
            }
        } else if status.as_u16() != 404 {
            let err_body = resp.text().await.unwrap_or_default();
            if status.as_u16() == 502
                && (err_body.contains("FlareSolverr")
                    || err_body.contains("403")
                    || err_body.contains("429"))
            {
                return Ok(Some(format!("upstream CF/rate-limited ({status})")));
            }
            return Err(format!("unexpected REST status {status}: {err_body}"));
        }
    }

    let Some(posts) = first_posts else {
        return Err("no posts found for tags yuri, 1girl, or bikini".to_owned());
    };
    let tag = active_tag.unwrap_or("yuri");
    println!("[{provider}] REST page 1 OK ({tag}, {} posts)", posts.len());

    // Pagination check (Page 2 and other)
    let page2_url = format!("{base_url}/api/{provider}/posts?tags={tag}&page=2&limit=3");
    let resp2 = client
        .get(&page2_url)
        .bearer_auth(api_key)
        .send()
        .await
        .map_err(|e| format!("page 2 request failed: {e}"))?;
    if resp2.status().is_success()
        && let Ok(body2) = resp2.json::<Value>().await
        && let Some(arr2) = body2.get("posts").and_then(Value::as_array)
        && !arr2.is_empty()
    {
        let id1 = posts[0].get("id");
        let id2 = arr2[0].get("id");
        println!("[{provider}] Pagination: page1={id1:?} | page2={id2:?}");
        if id1 == id2 {
            return Err(format!("page 1 and page 2 returned same ID: {id1:?}"));
        }
    }

    // Media proxy check
    let media_url = posts[0]
        .get("matoi_file_url")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "empty matoi_file_url".to_owned())?;
    let media_resp = client
        .get(media_url)
        .bearer_auth(api_key)
        .send()
        .await
        .map_err(|e| format!("media request failed: {e}"))?;
    if !media_resp.status().is_success() {
        return Err(format!(
            "media proxy failed: {} ({media_url})",
            media_resp.status()
        ));
    }
    println!("[{provider}] Media proxy OK: {media_url}");

    // Query completion check
    let qc_url = format!("{base_url}/api/{provider}/query_completion?tags=jeanne");
    let qc_resp = client
        .get(&qc_url)
        .bearer_auth(api_key)
        .send()
        .await
        .map_err(|e| format!("query_completion failed: {e}"))?;
    let qc_status = qc_resp.status();
    if qc_status.as_u16() == 502 {
        let qc_err = qc_resp.text().await.unwrap_or_default();
        if qc_err.contains("FlareSolverr") || qc_err.contains("403") {
            println!("[{provider}] Query completion WARN (CF/FlareSolverr): {qc_err}");
        } else {
            return Err(format!("query_completion status {qc_status}: {qc_err}"));
        }
    } else if !qc_status.is_success() && qc_status.as_u16() != 404 {
        return Err(format!("query_completion status {qc_status}"));
    } else {
        let qc_body: Value = qc_resp
            .json()
            .await
            .map_err(|e| format!("invalid query_completion JSON ({qc_status}): {e}"))?;
        let tags = qc_body
            .get("tags")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let preview: Vec<&str> = tags.iter().take(3).filter_map(Value::as_str).collect();
        println!(
            "[{provider}] Query completion {qc_status} ({} tags, first 3: {preview:?})",
            tags.len()
        );
    }

    // Single post detail check (/api/{provider}/post/{id})
    if let Some(first_id) = posts[0].get("id").and_then(Value::as_i64) {
        let single_url = format!("{base_url}/api/{provider}/post/{first_id}");
        let single_resp = client
            .get(&single_url)
            .bearer_auth(api_key)
            .send()
            .await
            .map_err(|e| format!("single post request failed: {e}"))?;
        let single_status = single_resp.status();
        if single_status.as_u16() == 502 {
            let err_txt = single_resp.text().await.unwrap_or_default();
            println!("[{provider}] Single post WARN (502): {err_txt}");
        } else if !single_status.is_success() {
            return Err(format!("single post status {single_status}"));
        } else {
            let sb: Value = single_resp
                .json()
                .await
                .map_err(|e| format!("invalid single post JSON: {e}"))?;
            let p = sb
                .get("post")
                .ok_or_else(|| format!("missing post object in {sb}"))?;
            let artists_len = p
                .get("artists")
                .and_then(Value::as_array)
                .map_or(0, Vec::len);
            let chars_len = p
                .get("characters")
                .and_then(Value::as_array)
                .map_or(0, Vec::len);
            let copy_len = p
                .get("copyrights")
                .and_then(Value::as_array)
                .map_or(0, Vec::len);
            let uploader = p.get("uploader").and_then(Value::as_str).unwrap_or("");
            println!(
                "[{provider}] Single post {first_id} OK (artists={artists_len}, chars={chars_len}, copyrights={copy_len}, uploader={uploader:?})"
            );
        }
    }

    // GraphQL check (per provider to stay well within complexity limits)
    let gql = format!(
        "query {{ {provider} {{ posts(tags: \"{tag}\", limit: 3, page: 1) {{ id matoi_file_url artists uploader }} completion(tags: \"jeanne\") }} }}"
    );
    let gql_resp = client
        .post(format!("{base_url}/api/graphql"))
        .bearer_auth(api_key)
        .json(&json!({ "query": gql }))
        .send()
        .await
        .map_err(|e| format!("GraphQL failed: {e}"))?;
    let gql_status = gql_resp.status();
    let gql_body: Value = gql_resp
        .json()
        .await
        .map_err(|e| format!("invalid GraphQL JSON ({gql_status}): {e}"))?;
    let gql_posts = gql_body
        .pointer(&format!("/data/{provider}/posts"))
        .and_then(Value::as_array)
        .ok_or_else(|| format!("missing GraphQL posts ({gql_status}) in {gql_body}"))?;
    if gql_posts.is_empty() {
        return Err(format!("empty GraphQL posts for {tag}"));
    }
    let gql_first_id = gql_posts[0].get("id");
    let gql_completion: Vec<&str> = gql_body
        .pointer(&format!("/data/{provider}/completion"))
        .and_then(Value::as_array)
        .map(|arr| arr.iter().take(3).filter_map(Value::as_str).collect())
        .unwrap_or_default();
    if let Some(errs) = gql_body.get("errors").and_then(Value::as_array)
        && !errs.is_empty()
    {
        println!(
            "[{provider}] GraphQL posts OK ({} posts, first_id={gql_first_id:?}), partial completion warning: {errs:?}",
            gql_posts.len()
        );
    } else {
        println!(
            "[{provider}] GraphQL OK ({} posts, first_id={gql_first_id:?}, completion first 3: {gql_completion:?})",
            gql_posts.len()
        );
    }

    Ok(None)
}

#[tokio::test]
#[ignore = "hits upstream danbooru.donmai.us"]
async fn test_danbooru() {
    load_env();
    let client = live_client(15, false);
    let url = "https://danbooru.donmai.us/tags.json?search[name_matches]=*jeanne*&search[order]=count&limit=10";
    let resp = client
        .get(url)
        .send()
        .await
        .unwrap_or_else(|e| panic!("danbooru request failed: {e}"));
    let status = resp.status();
    let body = resp.text().await.unwrap_or_default();
    println!("Status: {status}\nBody: {body}");
    assert!(status.is_success());
}

#[tokio::test]
#[ignore = "hits upstream rule34.xxx HTML tag table"]
async fn test_goquery() {
    let client = live_client(15, false);
    let url = "https://rule34.xxx/index.php?page=tags&s=list&tags=*jeanne*&sort=desc&order_by=index_count";
    let resp = client
        .get(url)
        .send()
        .await
        .unwrap_or_else(|e| panic!("rule34 tags request failed: {e}"));
    assert!(resp.status().is_success(), "status: {}", resp.status());
    let body = resp.text().await.unwrap_or_default();
    let doc = Html::parse_document(&body);
    let sel = Selector::parse("table.highlightable a").unwrap_or_else(|e| panic!("{e:?}"));

    let mut tags = Vec::new();
    for el in doc.select(&sel) {
        if let Some(href) = el.value().attr("href")
            && let Some((_, tail)) = href.split_once("&tags=")
        {
            let decoded_url: String = form_urlencoded::parse(tail.as_bytes())
                .next()
                .map(|(k, _)| k.into_owned())
                .unwrap_or_else(|| tail.replace('+', " "));
            let decoded = html_escape::decode_html_entities(&decoded_url).into_owned();
            tags.push(decoded);
        }
    }
    println!("Result Tags ({}): {tags:?}", tags.len());
    assert!(!tags.is_empty());
}

#[tokio::test]
#[ignore = "hits upstream e621.net"]
async fn test_e621() {
    load_env();
    let username = env_or("E621_API_ID", "");
    let api_key = env_or("E621_API_KEY", "");
    let base_url = env_or("E621_URL", "https://e621.net/posts.json");
    let limit = env_or("E621_RETURN_LIMIT", "5");

    let client = live_client(15, false);
    let mut req = client.get(format!("{base_url}?tags=yuri&limit={limit}&page=1"));
    if !username.is_empty() && !api_key.is_empty() {
        req = req.basic_auth(&username, Some(&api_key));
    }
    let resp = req
        .header(
            "User-Agent",
            format!("Matoi_Project/1.0 (by {username} on e621)"),
        )
        .send()
        .await
        .unwrap_or_else(|e| panic!("e621 request failed: {e}"));
    assert!(resp.status().is_success(), "status: {}", resp.status());
    let body: Value = resp
        .json()
        .await
        .unwrap_or_else(|e| panic!("invalid JSON: {e}"));
    let posts = body
        .get("posts")
        .and_then(Value::as_array)
        .unwrap_or_else(|| panic!("missing posts array"));
    println!("Fetched {} posts from e621", posts.len());
}

#[tokio::test]
#[ignore = "hits upstream e926.net"]
async fn test_e926() {
    load_env();
    let username = env_or("E926_API_ID", "");
    let api_key = env_or("E926_API_KEY", "");
    let base_url = env_or("E926_URL", "https://e926.net/posts.json");
    let limit = env_or("E926_RETURN_LIMIT", "5");

    let client = live_client(15, false);
    let mut req = client.get(format!("{base_url}?tags=yuri&limit={limit}&page=1"));
    if !username.is_empty() && !api_key.is_empty() {
        req = req.basic_auth(&username, Some(&api_key));
    }
    let ua = if username.is_empty() {
        "Matoi_Project/1.0".to_owned()
    } else {
        format!("Matoi_Project/1.0 (by {username} on e926)")
    };
    let resp = req
        .header("User-Agent", ua)
        .send()
        .await
        .unwrap_or_else(|e| panic!("e926 request failed: {e}"));
    assert!(resp.status().is_success(), "status: {}", resp.status());
    let body: Value = resp
        .json()
        .await
        .unwrap_or_else(|e| panic!("invalid JSON: {e}"));
    let posts = body
        .get("posts")
        .and_then(Value::as_array)
        .unwrap_or_else(|| panic!("missing posts array"));
    println!("Fetched {} posts from e926", posts.len());
}

#[tokio::test]
#[ignore = "hits upstream furbooru.org"]
async fn test_furbooru() {
    load_env();
    let base_url = env_or("FURBOORU_URL", "https://furbooru.org/api/v1");
    let api_key = env_or("FURBOORU_API_KEY", "");
    let mut url = format!("{base_url}/json/search/images?q=bikini&per_page=5&page=1");
    if !api_key.is_empty() {
        url.push_str(&format!("&key={api_key}"));
    }

    let resp = live_client(15, false)
        .get(&url)
        .send()
        .await
        .unwrap_or_else(|e| panic!("furbooru failed: {e}"));
    assert!(resp.status().is_success(), "status: {}", resp.status());
    let body: Value = resp
        .json()
        .await
        .unwrap_or_else(|e| panic!("invalid JSON: {e}"));
    let images = body
        .get("images")
        .and_then(Value::as_array)
        .unwrap_or_else(|| panic!("missing images array"));
    println!("Furbooru fetched {} images", images.len());
    assert!(!images.is_empty());
}

#[tokio::test]
#[ignore = "hits upstream derpibooru.org"]
async fn test_derpibooru() {
    load_env();
    let base_url = env_or("DERPIBOORU_URL", "https://derpibooru.org/api/v1");
    let api_key = env_or("DERPIBOORU_API_KEY", "");
    let mut url = format!("{base_url}/json/search/images?q=safe,+pony&per_page=5&page=1");
    if !api_key.is_empty() {
        url.push_str(&format!("&key={api_key}"));
    }

    let resp = live_client(15, false)
        .get(&url)
        .send()
        .await
        .unwrap_or_else(|e| panic!("derpibooru failed: {e}"));
    assert!(resp.status().is_success(), "status: {}", resp.status());
    let body: Value = resp
        .json()
        .await
        .unwrap_or_else(|e| panic!("invalid JSON: {e}"));
    let images = body
        .get("images")
        .and_then(Value::as_array)
        .unwrap_or_else(|| panic!("missing images array"));
    println!("Derpibooru fetched {} images", images.len());
    assert!(!images.is_empty());
}

#[tokio::test]
#[ignore = "hits upstream realbooru.com HTML"]
async fn test_realbooru() {
    let url = "https://realbooru.com/index.php?page=post&s=list&tags=sfw&pid=0";
    let resp = live_client(15, false)
        .get(url)
        .send()
        .await
        .unwrap_or_else(|e| panic!("realbooru failed: {e}"));
    assert!(resp.status().is_success(), "status: {}", resp.status());
    let body = resp.text().await.unwrap_or_default();
    let doc = Html::parse_document(&body);
    let thumb_sel = Selector::parse("div.col.thumb").unwrap_or_else(|e| panic!("{e:?}"));
    let img_sel = Selector::parse("img").unwrap_or_else(|e| panic!("{e:?}"));

    let mut count = 0usize;
    for node in doc.select(&thumb_sel) {
        let id = node
            .value()
            .attr("id")
            .unwrap_or("")
            .trim_start_matches('s');
        let preview = node
            .select(&img_sel)
            .next()
            .and_then(|img| img.value().attr("src"))
            .unwrap_or("");
        println!("ID={id} Preview={preview}");
        count += 1;
    }
    assert!(count > 0, "no realbooru thumbs parsed");
}

#[tokio::test]
#[ignore = "hits upstream konachan.net directly or via MATOI_FLARESOLVERR_URL"]
async fn test_konachan_net() {
    load_env();
    let fs_url = env_or("MATOI_FLARESOLVERR_URL", "");
    let target = "https://konachan.net/post.json?tags=yuri&limit=3&page=1";
    let client = live_client(70, false);

    let body = if !fs_url.is_empty() {
        println!("Using FlareSolverr: {fs_url}");
        let resp = client
            .post(&fs_url)
            .json(&json!({
                "cmd": "request.get",
                "url": target,
                "maxTimeout": 60000
            }))
            .send()
            .await
            .unwrap_or_else(|e| panic!("FlareSolverr failed: {e}"));
        let payload: Value = resp
            .json()
            .await
            .unwrap_or_else(|e| panic!("invalid FlareSolverr JSON: {e}"));
        let html_wrapped = payload
            .pointer("/solution/response")
            .and_then(Value::as_str)
            .unwrap_or_else(|| panic!("missing solution.response in {payload}"))
            .to_owned();
        if let Some(start) = html_wrapped.find("<pre")
            && let Some(gt) = html_wrapped[start..].find('>')
            && let Some(end) = html_wrapped[start + gt + 1..].find("</pre>")
        {
            html_wrapped[start + gt + 1..start + gt + 1 + end].to_owned()
        } else {
            html_wrapped
        }
    } else {
        println!("FlareSolverr not configured; fetching directly");
        let resp = client
            .get(target)
            .send()
            .await
            .unwrap_or_else(|e| panic!("konachan.net failed: {e}"));
        assert!(resp.status().is_success(), "status: {}", resp.status());
        resp.text().await.unwrap_or_default()
    };

    let posts: Value =
        serde_json::from_str(&body).unwrap_or_else(|e| panic!("invalid posts JSON: {e}\n{body}"));
    let arr = posts
        .as_array()
        .unwrap_or_else(|| panic!("expected posts array"));
    println!("Konachan.net returned {} posts", arr.len());
    assert!(!arr.is_empty());
}

#[tokio::test]
#[ignore = "hits upstream api.rule34.xxx"]
async fn test_rule34() {
    load_env();
    let insecure = env_or("MATOI_INSECURE_TLS", "false").eq_ignore_ascii_case("true");
    let url = "https://api.rule34.xxx/index.php?page=dapi&s=post&q=index&json=1&limit=2";
    let resp = live_client(15, insecure)
        .get(url)
        .send()
        .await
        .unwrap_or_else(|e| panic!("rule34 failed: {e}"));
    let status = resp.status();
    let body = resp.text().await.unwrap_or_default();
    println!("Status: {status} | Len: {}", body.len());
    assert!(status.is_success());
}

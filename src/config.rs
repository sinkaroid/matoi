use std::env;
use std::time::Duration;

use url::Url;

pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const RUST_VERSION: &str = env!("CARGO_PKG_RUST_VERSION");

pub fn default_user_agent() -> String {
    format!("matoi/{APP_VERSION} Rust/{RUST_VERSION}")
}

#[derive(Debug, Clone)]
pub struct Config {
    pub host: String,
    pub port: u16,
    pub resolver_url: String,
    pub user_agent: String,
    pub enable_logs: bool,
    pub enable_graphql: bool,
    pub api_key: String,
    pub redis_url: String,
    pub redis_expire_cache: Duration,
    pub post_rest_return_limit: usize,
    pub flaresolverr_url: String,
    pub e621_api_id: String,
    pub e621_api_key: String,
    pub e926_api_id: String,
    pub e926_api_key: String,
    pub furbooru_api_key: String,
    pub derpibooru_api_key: String,
    pub danbooru_api_id: String,
    pub danbooru_api_key: String,
    pub gelbooru_api_key: String,
    pub gelbooru_user_id: String,
    pub rule34_api_id: String,
    pub rule34_api_key: String,
    pub insecure_tls: bool,
    pub malloc_trim: bool,
    pub proxy_url: Option<String>,
    pub proxy_media: bool,
    pub upstream_connect_timeout: Duration,
    pub upstream_timeout: Duration,
}

impl Config {
    pub fn load() -> Result<Self, String> {
        // Container/CI deployments may omit `.env`; warn only on unexpected I/O/parse failures.
        if let Err(err) = dotenvy::dotenv()
            && !err.not_found()
        {
            eprintln!("Warning: failed to load .env file: {err}");
        }
        Self::from_env_vars(|k| env::var(k).ok())
    }

    pub(crate) fn from_env_vars<F>(get: F) -> Result<Self, String>
    where
        F: Fn(&str) -> Option<String>,
    {
        let non_empty = |key: &str| -> Option<String> {
            get(key)
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty())
        };

        let host = non_empty("MATOI_HOST").unwrap_or_else(|| "0.0.0.0".to_owned());

        let port = non_empty("MATOI_PORT")
            .and_then(|s| s.parse::<u16>().ok())
            .filter(|&p| p > 0)
            .unwrap_or(3000);

        let redis_url =
            non_empty("MATOI_REDIS_URL").unwrap_or_else(|| "redis://localhost:6379".to_owned());

        let expire_minutes = non_empty("MATOI_REDIS_EXPIRE_CACHE")
            .and_then(|s| s.parse::<u64>().ok())
            .filter(|&m| m > 0)
            .unwrap_or(5);

        let post_rest_return_limit = non_empty("MATOI_POST_REST_RETURN_LIMIT")
            .and_then(|s| s.parse::<usize>().ok())
            .filter(|&l| l > 0)
            .unwrap_or(100);

        let user_agent = non_empty("MATOI_USER_AGENT").unwrap_or_else(default_user_agent);

        let enable_logs =
            non_empty("MATOI_ENABLE_LOGS").is_some_and(|v| v.eq_ignore_ascii_case("true"));
        let enable_graphql =
            non_empty("MATOI_GRAPHQL").is_some_and(|v| v.eq_ignore_ascii_case("true"));
        let insecure_tls =
            non_empty("MATOI_INSECURE_TLS").is_some_and(|v| v.eq_ignore_ascii_case("true"));
        let malloc_trim = non_empty("MALLOC_TRIM").is_some_and(|v| v.eq_ignore_ascii_case("true"));

        let proxy_url = non_empty("PROXY_URL")
            .or_else(|| non_empty("MATOI_PROXY_URL"))
            .map(|raw| validate_proxy_url(&raw))
            .transpose()?;
        let proxy_media = non_empty("PROXY_MEDIA").is_some_and(|v| v.eq_ignore_ascii_case("true"));

        let connect_secs = parse_timeout_secs(
            non_empty("UPSTREAM_CONNECT_TIMEOUT_SECS"),
            "UPSTREAM_CONNECT_TIMEOUT_SECS",
            10,
        )?;
        let timeout_secs = parse_timeout_secs(
            non_empty("UPSTREAM_TIMEOUT_SECS"),
            "UPSTREAM_TIMEOUT_SECS",
            30,
        )?;

        Ok(Self {
            host,
            port,
            resolver_url: non_empty("MATOI_RESOLVER_URL").unwrap_or_default(),
            user_agent,
            enable_logs,
            enable_graphql,
            api_key: non_empty("MATOI_API_KEY").unwrap_or_default(),
            redis_url,
            redis_expire_cache: Duration::from_secs(expire_minutes * 60),
            post_rest_return_limit,
            flaresolverr_url: non_empty("MATOI_FLARESOLVERR_URL").unwrap_or_default(),
            e621_api_id: non_empty("E621_API_ID").unwrap_or_default(),
            e621_api_key: non_empty("E621_API_KEY").unwrap_or_default(),
            e926_api_id: non_empty("E926_API_ID").unwrap_or_default(),
            e926_api_key: non_empty("E926_API_KEY").unwrap_or_default(),
            furbooru_api_key: non_empty("FURBOORU_API_KEY").unwrap_or_default(),
            derpibooru_api_key: non_empty("DERPIBOORU_API_KEY").unwrap_or_default(),
            danbooru_api_id: non_empty("DANBOORU_API_ID").unwrap_or_default(),
            danbooru_api_key: non_empty("DANBOORU_API_KEY").unwrap_or_default(),
            gelbooru_api_key: non_empty("GELBOORU_API_KEY").unwrap_or_default(),
            gelbooru_user_id: non_empty("GELBOORU_API_ID").unwrap_or_default(),
            rule34_api_id: non_empty("RULE34_API_ID").unwrap_or_default(),
            rule34_api_key: non_empty("RULE34_API_KEY").unwrap_or_default(),
            insecure_tls,
            malloc_trim,
            proxy_url,
            proxy_media,
            upstream_connect_timeout: Duration::from_secs(connect_secs),
            upstream_timeout: Duration::from_secs(timeout_secs),
        })
    }
}

/// Validates an optional upstream proxy URL (`http://`, `https://`, `socks5://`, `socks5h://`).
pub(crate) fn validate_proxy_url(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    let parsed =
        Url::parse(trimmed).map_err(|_| "Invalid PROXY_URL: must be a valid URL".to_owned())?;
    let scheme = parsed.scheme();
    if !matches!(scheme, "http" | "https" | "socks5" | "socks5h") {
        return Err(format!(
            "Invalid PROXY_URL scheme '{scheme}': expected http, https, socks5, or socks5h"
        ));
    }
    if parsed.host_str().is_none_or(str::is_empty) {
        return Err("Invalid PROXY_URL: missing proxy host".to_owned());
    }
    Ok(trimmed.to_owned())
}

fn parse_timeout_secs(raw: Option<String>, name: &str, default: u64) -> Result<u64, String> {
    match raw {
        Some(val) => {
            let secs = val
                .parse::<u64>()
                .map_err(|_| format!("Invalid {name}: '{val}' must be a positive integer"))?;
            if secs == 0 {
                return Err(format!("Invalid {name}: must be greater than 0"));
            }
            Ok(secs)
        }
        None => Ok(default),
    }
}

pub fn sanitize_url_credentials(raw: &str) -> String {
    match Url::parse(raw) {
        Ok(mut parsed) => {
            if parsed.password().is_some() && parsed.set_password(Some("***")).is_err() {
                return "<opaque-url>".to_owned();
            }
            if !parsed.username().is_empty() && parsed.set_username("***").is_err() {
                return "<opaque-url>".to_owned();
            }
            parsed.to_string()
        }
        Err(_) => "<invalid-url>".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[test]
    fn sanitize_url_masks_credentials() {
        let masked = sanitize_url_credentials("redis://admin:secret123@203.0.113.10:6379/0");
        assert!(!masked.contains("secret123"));
        assert!(!masked.contains("admin"));
        assert!(masked.contains("203.0.113.10:6379"));

        let masked_proxy =
            sanitize_url_credentials("http://proxyuser:proxypass@203.0.113.20:45050");
        assert!(!masked_proxy.contains("proxypass"));
        assert!(!masked_proxy.contains("proxyuser"));
        assert!(masked_proxy.contains("203.0.113.20:45050"));
    }

    #[test]
    fn default_user_agent_matches_jandapress_format() {
        let ua = default_user_agent();
        assert_eq!(ua, format!("matoi/{APP_VERSION} Rust/{RUST_VERSION}"));
        assert!(ua.contains("Rust/1.98.0"));
    }

    #[test]
    fn validates_proxy_url_variants_and_fallbacks() {
        for valid in [
            "http://203.0.113.10:45050",
            "https://user:pass@proxy.example.com:8443",
            "socks5://127.0.0.1:1080",
            "  socks5h://user:pass@proxy.example.com:1080  ",
        ] {
            let mut map = HashMap::new();
            map.insert("PROXY_URL", valid.to_owned());
            let cfg = Config::from_env_vars(|k| map.get(k).cloned()).unwrap();
            assert_eq!(cfg.proxy_url.as_deref(), Some(valid.trim()));
        }

        // Blank -> None
        let mut blank = HashMap::new();
        blank.insert("PROXY_URL", "   ".to_owned());
        let cfg = Config::from_env_vars(|k| blank.get(k).cloned()).unwrap();
        assert!(cfg.proxy_url.is_none());

        // MATOI_PROXY_URL fallback when PROXY_URL is absent
        let mut fallback = HashMap::new();
        fallback.insert(
            "MATOI_PROXY_URL",
            "socks5h://proxy.example.com:40000".to_owned(),
        );
        let cfg = Config::from_env_vars(|k| fallback.get(k).cloned()).unwrap();
        assert_eq!(
            cfg.proxy_url.as_deref(),
            Some("socks5h://proxy.example.com:40000")
        );

        // Invalid schemes & URLs fail fast
        for invalid in [
            "ftp://proxy.example.com:21",
            "not-a-valid-url",
            "http://:8080",
        ] {
            let mut bad = HashMap::new();
            bad.insert("PROXY_URL", invalid.to_owned());
            assert!(
                Config::from_env_vars(|k| bad.get(k).cloned()).is_err(),
                "expected error for {invalid}"
            );
        }
    }

    #[test]
    fn parses_custom_upstream_timeouts_and_rejects_invalid() {
        let mut map = HashMap::new();
        map.insert("UPSTREAM_CONNECT_TIMEOUT_SECS", "7".to_owned());
        map.insert("UPSTREAM_TIMEOUT_SECS", "45".to_owned());
        let cfg = Config::from_env_vars(|k| map.get(k).cloned()).unwrap();
        assert_eq!(cfg.upstream_connect_timeout, Duration::from_secs(7));
        assert_eq!(cfg.upstream_timeout, Duration::from_secs(45));

        let mut zero = HashMap::new();
        zero.insert("UPSTREAM_CONNECT_TIMEOUT_SECS", "0".to_owned());
        assert!(Config::from_env_vars(|k| zero.get(k).cloned()).is_err());
    }

    #[test]
    fn parses_proxy_media_flag() {
        let defaults = Config::from_env_vars(|_| None).unwrap();
        assert!(!defaults.proxy_media);

        let mut enabled = HashMap::new();
        enabled.insert("PROXY_MEDIA", "true".to_owned());
        let cfg = Config::from_env_vars(|k| enabled.get(k).cloned()).unwrap();
        assert!(cfg.proxy_media);
    }
}

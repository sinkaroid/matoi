use std::env;
use std::time::Duration;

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
}

impl Config {
    pub fn load() -> Self {
        let _ = dotenvy::dotenv();

        let host = env_str("MATOI_HOST")
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "0.0.0.0".to_owned());

        let port = env_str("MATOI_PORT")
            .and_then(|s| s.parse::<u16>().ok())
            .filter(|&p| p > 0)
            .unwrap_or(3000);

        let redis_url = env_str("MATOI_REDIS_URL")
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "redis://localhost:6379".to_owned());

        let expire_minutes = env_str("MATOI_REDIS_EXPIRE_CACHE")
            .and_then(|s| s.trim().parse::<u64>().ok())
            .filter(|&m| m > 0)
            .unwrap_or(5);

        let post_rest_return_limit = env_str("MATOI_POST_REST_RETURN_LIMIT")
            .and_then(|s| s.trim().parse::<usize>().ok())
            .filter(|&l| l > 0)
            .unwrap_or(100);

        let user_agent = env_str("MATOI_USER_AGENT")
            .filter(|s| !s.is_empty())
            .unwrap_or_else(default_user_agent);

        let enable_logs = env_bool("MATOI_ENABLE_LOGS", false);
        let enable_graphql = env_bool("MATOI_GRAPHQL", false);
        let insecure_tls = env_bool("MATOI_INSECURE_TLS", false);
        let malloc_trim = env_bool("MALLOC_TRIM", false);

        Self {
            host,
            port,
            resolver_url: env_str("MATOI_RESOLVER_URL").unwrap_or_default(),
            user_agent,
            enable_logs,
            enable_graphql,
            api_key: env_str("MATOI_API_KEY").unwrap_or_default(),
            redis_url,
            redis_expire_cache: Duration::from_secs(expire_minutes * 60),
            post_rest_return_limit,
            flaresolverr_url: env_str("MATOI_FLARESOLVERR_URL").unwrap_or_default(),
            e621_api_id: env_str("E621_API_ID").unwrap_or_default(),
            e621_api_key: env_str("E621_API_KEY").unwrap_or_default(),
            e926_api_id: env_str("E926_API_ID").unwrap_or_default(),
            e926_api_key: env_str("E926_API_KEY").unwrap_or_default(),
            furbooru_api_key: env_str("FURBOORU_API_KEY").unwrap_or_default(),
            derpibooru_api_key: env_str("DERPIBOORU_API_KEY").unwrap_or_default(),
            danbooru_api_id: env_str("DANBOORU_API_ID").unwrap_or_default(),
            danbooru_api_key: env_str("DANBOORU_API_KEY").unwrap_or_default(),
            gelbooru_api_key: env_str("GELBOORU_API_KEY").unwrap_or_default(),
            gelbooru_user_id: env_str("GELBOORU_API_ID").unwrap_or_default(),
            rule34_api_id: env_str("RULE34_API_ID").unwrap_or_default(),
            rule34_api_key: env_str("RULE34_API_KEY").unwrap_or_default(),
            insecure_tls,
            malloc_trim,
        }
    }
}

fn env_str(key: &str) -> Option<String> {
    env::var(key).ok()
}

fn env_bool(key: &str, default: bool) -> bool {
    match env::var(key) {
        Ok(v) => v.trim().eq_ignore_ascii_case("true"),
        Err(_) => default,
    }
}

pub fn sanitize_url_credentials(raw: &str) -> String {
    match url::Url::parse(raw) {
        Ok(mut parsed) => {
            if parsed.password().is_some() {
                let _ = parsed.set_password(Some("***"));
            }
            if !parsed.username().is_empty() {
                let _ = parsed.set_username("***");
            }
            parsed.to_string()
        }
        Err(_) => "<invalid-url>".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_url_masks_credentials() {
        let masked = sanitize_url_credentials("redis://admin:secret123@203.0.113.10:6379/0");
        assert!(!masked.contains("secret123"));
        assert!(!masked.contains("admin"));
        assert!(masked.contains("203.0.113.10:6379"));
    }

    #[test]
    fn default_user_agent_matches_jandapress_format() {
        let ua = default_user_agent();
        assert_eq!(ua, format!("matoi/{APP_VERSION} Rust/{RUST_VERSION}"));
        assert!(ua.contains("Rust/1.98.0"));
    }
}

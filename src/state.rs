use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use reqwest::{NoProxy, Proxy, StatusCode};
use tokio::sync::RwLock;
use url::Url;

use crate::cache::CacheManager;
use crate::config::{Config, sanitize_url_credentials};
use crate::metrics::Metrics;

const PROXY_COOLDOWN_SECS: u64 = 60;

#[derive(Clone)]
pub struct AppState {
    pub cfg: Arc<Config>,
    pub http: reqwest::Client,
    proxy_http: Option<reqwest::Client>,
    proxy_cooldown_until: Arc<AtomicU64>,
    proxy_tripped: Arc<AtomicBool>,
    pub cache: CacheManager,
    pub metrics: Arc<Metrics>,
    pub start_time: Instant,
    pub server_location: Arc<RwLock<Option<String>>>,
}

impl AppState {
    pub async fn new(cfg: Config) -> Result<Self, Box<dyn std::error::Error + Send + Sync>> {
        let http = build_direct_client(&cfg)?;
        let proxy_http = build_proxy_client(&cfg)?;
        let cache = CacheManager::init(&cfg).await?;

        Ok(Self {
            cfg: Arc::new(cfg),
            http,
            proxy_http,
            proxy_cooldown_until: Arc::new(AtomicU64::new(0)),
            proxy_tripped: Arc::new(AtomicBool::new(false)),
            cache,
            metrics: Arc::new(Metrics::new()),
            start_time: Instant::now(),
            server_location: Arc::new(RwLock::new(None)),
        })
    }

    #[cfg(test)]
    pub(crate) fn new_for_test(
        cfg: Config,
    ) -> Result<Self, Box<dyn std::error::Error + Send + Sync>> {
        let http = build_direct_client(&cfg)?;
        let proxy_http = build_proxy_client(&cfg)?;
        let cache = CacheManager::noop_for_test(cfg.redis_expire_cache);

        Ok(Self {
            cfg: Arc::new(cfg),
            http,
            proxy_http,
            proxy_cooldown_until: Arc::new(AtomicU64::new(0)),
            proxy_tripped: Arc::new(AtomicBool::new(false)),
            cache,
            metrics: Arc::new(Metrics::new()),
            start_time: Instant::now(),
            server_location: Arc::new(RwLock::new(None)),
        })
    }

    /// Executes an upstream request through `PROXY_URL` when healthy, automatically falling back
    /// to direct `self.http` with a 60s circuit-breaker cooldown if the proxy fails or returns 407.
    pub async fn send_with_direct_fallback<F>(
        &self,
        build_req: F,
    ) -> Result<reqwest::Response, reqwest::Error>
    where
        F: Fn(&reqwest::Client) -> reqwest::RequestBuilder,
    {
        if let Some(resp) = self.try_send_via_proxy(&build_req).await {
            return Ok(resp);
        }
        build_req(&self.http).send().await
    }

    /// Executes media CDN requests directly first for minimal latency and zero proxy bandwidth waste,
    /// falling back to `PROXY_URL` only if direct fails or returns 403/451/503 (or always proxying
    /// first when `PROXY_MEDIA=true`).
    pub async fn send_direct_with_proxy_fallback<F>(
        &self,
        build_req: F,
    ) -> Result<reqwest::Response, reqwest::Error>
    where
        F: Fn(&reqwest::Client) -> reqwest::RequestBuilder,
    {
        if self.cfg.proxy_media {
            return self.send_with_direct_fallback(build_req).await;
        }

        match build_req(&self.http).send().await {
            Ok(resp) if !matches!(resp.status().as_u16(), 403 | 451 | 503) => Ok(resp),
            Ok(direct_resp) => Ok(self
                .try_send_via_proxy(&build_req)
                .await
                .unwrap_or(direct_resp)),
            Err(direct_err) => match self.try_send_via_proxy(&build_req).await {
                Some(proxy_resp) => Ok(proxy_resp),
                None => Err(direct_err),
            },
        }
    }

    async fn try_send_via_proxy<F>(&self, build_req: &F) -> Option<reqwest::Response>
    where
        F: Fn(&reqwest::Client) -> reqwest::RequestBuilder,
    {
        let proxy_client = self.proxy_http.as_ref()?;
        let now = now_unix_secs();
        if now < self.proxy_cooldown_until.load(Ordering::Relaxed) {
            return None;
        }

        match build_req(proxy_client).send().await {
            Ok(resp) if resp.status() != StatusCode::PROXY_AUTHENTICATION_REQUIRED => {
                if self.proxy_tripped.swap(false, Ordering::Relaxed) {
                    self.proxy_cooldown_until.store(0, Ordering::Relaxed);
                    tracing::info!("Upstream proxy recovered; resuming proxied routing");
                }
                Some(resp)
            }
            Ok(_) => {
                self.trip_proxy_cooldown(now, "proxy returned 407 Proxy Authentication Required");
                None
            }
            Err(err) => {
                self.trip_proxy_cooldown(now, &err.to_string());
                None
            }
        }
    }

    fn trip_proxy_cooldown(&self, now_secs: u64, reason: &str) {
        self.proxy_cooldown_until.store(
            now_secs.saturating_add(PROXY_COOLDOWN_SECS),
            Ordering::Relaxed,
        );
        if !self.proxy_tripped.swap(true, Ordering::Relaxed) {
            tracing::warn!(
                "Upstream proxy unavailable ({reason}); falling back to direct for {PROXY_COOLDOWN_SECS}s"
            );
        }
    }

    #[cfg(test)]
    pub(crate) fn is_proxy_in_cooldown(&self) -> bool {
        self.proxy_tripped.load(Ordering::Relaxed)
            && now_unix_secs() < self.proxy_cooldown_until.load(Ordering::Relaxed)
    }
}

fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn base_client_builder(cfg: &Config) -> reqwest::ClientBuilder {
    reqwest::Client::builder()
        .tcp_keepalive(Some(Duration::from_secs(60)))
        .connect_timeout(cfg.upstream_connect_timeout)
        .read_timeout(cfg.upstream_timeout)
        .danger_accept_invalid_certs(cfg.insecure_tls)
}

fn build_direct_client(cfg: &Config) -> Result<reqwest::Client, reqwest::Error> {
    base_client_builder(cfg).build()
}

fn build_proxy_client(
    cfg: &Config,
) -> Result<Option<reqwest::Client>, Box<dyn std::error::Error + Send + Sync>> {
    let no_proxy_list = build_no_proxy_list(&cfg.flaresolverr_url);
    build_proxy_client_with_no_proxy(cfg, Some(&no_proxy_list))
}

fn build_proxy_client_with_no_proxy(
    cfg: &Config,
    no_proxy_list: Option<&str>,
) -> Result<Option<reqwest::Client>, Box<dyn std::error::Error + Send + Sync>> {
    let Some(proxy_url) = &cfg.proxy_url else {
        return Ok(None);
    };

    let mut proxy = Proxy::all(proxy_url)?;
    if let Some(list) = no_proxy_list {
        proxy = proxy.no_proxy(NoProxy::from_string(list));
    }
    let client = base_client_builder(cfg).proxy(proxy).build()?;
    tracing::info!(
        "Upstream proxy enabled (direct HTTP fallback on failure): {}",
        sanitize_url_credentials(proxy_url)
    );
    Ok(Some(client))
}

/// Excludes loopback and any configured FlareSolverr host from upstream proxy routing
/// so local/container FlareSolverr sidecars remain directly reachable.
pub(crate) fn build_no_proxy_list(flaresolverr_url: &str) -> String {
    let mut hosts = vec![
        "localhost".to_owned(),
        "127.0.0.1".to_owned(),
        "::1".to_owned(),
    ];

    if let Ok(parsed) = Url::parse(flaresolverr_url.trim())
        && let Some(host) = parsed.host_str()
    {
        let clean = host.trim_matches(['[', ']']).to_owned();
        if !clean.is_empty() && !hosts.iter().any(|h| h.eq_ignore_ascii_case(&clean)) {
            hosts.push(clean);
        }
    }

    hosts.join(",")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    #[test]
    fn no_proxy_includes_loopback_and_flaresolverr_host() {
        let list = build_no_proxy_list("http://203.0.113.50:8191/v1");
        assert!(list.contains("localhost"));
        assert!(list.contains("127.0.0.1"));
        assert!(list.contains("::1"));
        assert!(list.contains("203.0.113.50"));

        let container_list = build_no_proxy_list("http://flaresolverr:8191/v1");
        assert!(container_list.contains("flaresolverr"));
    }

    #[test]
    fn builds_http_client_with_http_and_socks5h_proxies() {
        for proxy in [
            "http://user:pass@proxy.example.com:45050",
            "socks5h://user:pass@proxy.example.com:1080",
        ] {
            let mut env_map = HashMap::new();
            env_map.insert("PROXY_URL", proxy.to_owned());
            env_map.insert(
                "MATOI_FLARESOLVERR_URL",
                "http://flaresolverr.example.com:8191/v1".to_owned(),
            );
            let cfg = Config::from_env_vars(|k| env_map.get(k).cloned()).unwrap();
            assert!(build_proxy_client(&cfg).unwrap().is_some());
        }
    }

    #[tokio::test]
    async fn dead_proxy_trips_cooldown_and_falls_back_to_direct() {
        // Bind a mock direct HTTP server on 127.0.0.1
        let target_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let target_addr = target_listener.local_addr().unwrap();
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = target_listener.accept().await {
                let mut buf = [0_u8; 512];
                let _ = stream.read(&mut buf).await;
                let _ = stream
                    .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 9\r\n\r\ndirect-ok")
                    .await;
            }
        });

        // Bind a mock proxy returning 407 Proxy Authentication Required
        let dead_proxy_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let dead_proxy_addr = dead_proxy_listener.local_addr().unwrap();
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = dead_proxy_listener.accept().await {
                let mut buf = [0_u8; 512];
                let _ = stream.read(&mut buf).await;
                let _ = stream
                    .write_all(
                        b"HTTP/1.1 407 Proxy Authentication Required\r\nContent-Length: 0\r\n\r\n",
                    )
                    .await;
            }
        });

        let mut env_map = HashMap::new();
        env_map.insert("PROXY_URL", format!("http://{dead_proxy_addr}"));
        let cfg = Config::from_env_vars(|k| env_map.get(k).cloned()).unwrap();
        let state = AppState {
            http: build_direct_client(&cfg).unwrap(),
            proxy_http: build_proxy_client_with_no_proxy(&cfg, None).unwrap(),
            proxy_cooldown_until: Arc::new(AtomicU64::new(0)),
            proxy_tripped: Arc::new(AtomicBool::new(false)),
            cache: CacheManager::noop_for_test(cfg.redis_expire_cache),
            metrics: Arc::new(Metrics::new()),
            start_time: Instant::now(),
            server_location: Arc::new(RwLock::new(None)),
            cfg: Arc::new(cfg),
        };

        let resp = state
            .send_with_direct_fallback(|c| c.get(format!("http://{target_addr}/")))
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        assert_eq!(resp.text().await.unwrap(), "direct-ok");
        assert!(state.is_proxy_in_cooldown());
    }

    #[tokio::test]
    async fn direct_first_skips_proxy_on_200_and_falls_back_on_403() {
        let ok_server = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let ok_addr = ok_server.local_addr().unwrap();
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = ok_server.accept().await {
                let mut buf = [0_u8; 512];
                let _ = stream.read(&mut buf).await;
                let _ = stream
                    .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 6\r\n\r\ndirect")
                    .await;
            }
        });

        let forbidden_server = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let forbidden_addr = forbidden_server.local_addr().unwrap();
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = forbidden_server.accept().await {
                let mut buf = [0_u8; 512];
                let _ = stream.read(&mut buf).await;
                let _ = stream
                    .write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n")
                    .await;
            }
        });

        let mock_proxy = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mock_proxy_addr = mock_proxy.local_addr().unwrap();
        let proxy_hits = Arc::new(AtomicU64::new(0));
        let hits_bg = Arc::clone(&proxy_hits);
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = mock_proxy.accept().await {
                hits_bg.fetch_add(1, Ordering::Relaxed);
                let mut buf = [0_u8; 512];
                let _ = stream.read(&mut buf).await;
                let _ = stream
                    .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 9\r\n\r\nvia-proxy")
                    .await;
            }
        });

        let mut env_map = HashMap::new();
        env_map.insert("PROXY_URL", format!("http://{mock_proxy_addr}"));
        let cfg = Config::from_env_vars(|k| env_map.get(k).cloned()).unwrap();
        let state = AppState {
            http: build_direct_client(&cfg).unwrap(),
            proxy_http: build_proxy_client_with_no_proxy(&cfg, None).unwrap(),
            proxy_cooldown_until: Arc::new(AtomicU64::new(0)),
            proxy_tripped: Arc::new(AtomicBool::new(false)),
            cache: CacheManager::noop_for_test(cfg.redis_expire_cache),
            metrics: Arc::new(Metrics::new()),
            start_time: Instant::now(),
            server_location: Arc::new(RwLock::new(None)),
            cfg: Arc::new(cfg),
        };

        // 1. Direct returns 200 -> proxy is NOT touched at all
        let direct_resp = state
            .send_direct_with_proxy_fallback(|c| c.get(format!("http://{ok_addr}/media.jpg")))
            .await
            .unwrap();
        assert_eq!(direct_resp.text().await.unwrap(), "direct");
        assert_eq!(proxy_hits.load(Ordering::Relaxed), 0);

        // 2. Direct returns 403 -> seamlessly falls back to proxy
        let proxied_resp = state
            .send_direct_with_proxy_fallback(|c| {
                c.get(format!("http://{forbidden_addr}/blocked.jpg"))
            })
            .await
            .unwrap();
        assert_eq!(proxied_resp.text().await.unwrap(), "via-proxy");
        assert_eq!(proxy_hits.load(Ordering::Relaxed), 1);
    }
}

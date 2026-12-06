use std::sync::Arc;
use std::time::{Duration, Instant};

use tokio::sync::RwLock;

use crate::cache::CacheManager;
use crate::config::Config;
use crate::metrics::Metrics;

#[derive(Clone)]
pub struct AppState {
    pub cfg: Arc<Config>,
    pub http: reqwest::Client,
    pub cache: CacheManager,
    pub metrics: Arc<Metrics>,
    pub start_time: Instant,
    pub server_location: Arc<RwLock<Option<String>>>,
}

impl AppState {
    pub async fn new(cfg: Config) -> Result<Self, reqwest::Error> {
        let http = reqwest::Client::builder()
            .tcp_keepalive(Some(Duration::from_secs(60)))
            .connect_timeout(Duration::from_secs(10))
            .read_timeout(Duration::from_secs(30))
            .danger_accept_invalid_certs(cfg.insecure_tls)
            .build()?;

        let cache = CacheManager::init(&cfg).await;

        Ok(Self {
            cfg: Arc::new(cfg),
            http,
            cache,
            metrics: Arc::new(Metrics::new()),
            start_time: Instant::now(),
            server_location: Arc::new(RwLock::new(None)),
        })
    }
}

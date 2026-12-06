use std::sync::Arc;
use std::time::Duration;

use deadpool_redis::redis::AsyncCommands;
use deadpool_redis::{Config as RedisConfig, Pool, Runtime};
use moka::future::Cache;
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::config::{Config, sanitize_url_credentials};

#[derive(Clone)]
pub struct CacheManager {
    pool: Option<Pool>,
    fallback: Cache<String, Arc<str>>,
    ttl: Duration,
}

impl CacheManager {
    pub async fn init(cfg: &Config) -> Self {
        let fallback = Cache::builder()
            .max_capacity(2_048)
            .time_to_live(cfg.redis_expire_cache)
            .build();

        let sanitized = sanitize_url_credentials(&cfg.redis_url);
        let pool = match RedisConfig::from_url(&cfg.redis_url).create_pool(Some(Runtime::Tokio1)) {
            Ok(pool) => match tokio::time::timeout(Duration::from_secs(3), async {
                let mut conn = pool.get().await?;
                let _: String = deadpool_redis::redis::cmd("PING")
                    .query_async(&mut *conn)
                    .await?;
                Ok::<(), Box<dyn std::error::Error + Send + Sync>>(())
            })
            .await
            {
                Ok(Ok(())) => {
                    tracing::info!("Redis connected successfully ({sanitized})");
                    Some(pool)
                }
                Ok(Err(err)) => {
                    tracing::warn!(
                        "Redis PING failed ({sanitized}): {err}; using bounded in-memory fallback"
                    );
                    None
                }
                Err(_) => {
                    tracing::warn!(
                        "Redis PING timed out ({sanitized}); using bounded in-memory fallback"
                    );
                    None
                }
            },
            Err(err) => {
                tracing::warn!(
                    "Invalid Redis config ({sanitized}): {err}; using bounded in-memory fallback"
                );
                None
            }
        };

        Self {
            pool,
            fallback,
            ttl: cfg.redis_expire_cache,
        }
    }

    pub async fn get_json<T: DeserializeOwned>(&self, key: &str) -> Option<T> {
        if let Some(pool) = &self.pool
            && let Ok(mut conn) = pool.get().await
            && let Ok(Some(raw)) = conn.get::<_, Option<String>>(key).await
            && let Ok(parsed) = serde_json::from_str::<T>(&raw)
        {
            return Some(parsed);
        }

        if let Some(raw) = self.fallback.get(key).await
            && let Ok(parsed) = serde_json::from_str::<T>(&raw)
        {
            return Some(parsed);
        }

        None
    }

    pub async fn set_json<T: Serialize>(&self, key: &str, value: &T) {
        let Ok(raw) = serde_json::to_string(value) else {
            return;
        };

        self.fallback
            .insert(key.to_owned(), Arc::from(raw.as_str()))
            .await;

        if let Some(pool) = &self.pool {
            let ttl_secs = self.ttl.as_secs().max(1);
            if let Ok(mut conn) = pool.get().await
                && let Err(err) = conn.set_ex::<_, _, ()>(key, raw, ttl_secs).await
            {
                tracing::debug!("Redis set_ex error for {key}: {err}");
            }
        }
    }
}

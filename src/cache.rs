use std::time::Duration;

use deadpool_redis::redis::AsyncCommands;
use deadpool_redis::{Config as RedisConfig, Pool, Runtime};
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::config::{Config, sanitize_url_credentials};

const REDIS_KEEPALIVE_INTERVAL: Duration = Duration::from_secs(12 * 60 * 60);
const REDIS_KEEPALIVE_KEY: &str = "abc";
const REDIS_KEEPALIVE_VALUE: &str = "123";

#[derive(Clone)]
pub struct CacheManager {
    pool: Option<Pool>,
    ttl: Duration,
}

impl CacheManager {
    /// Initializes Redis connection pool and verifies connectivity with `PING`, failing fast on error.
    pub async fn init(cfg: &Config) -> Result<Self, String> {
        let sanitized = sanitize_url_credentials(&cfg.redis_url);
        let pool = RedisConfig::from_url(&cfg.redis_url)
            .create_pool(Some(Runtime::Tokio1))
            .map_err(|err| format!("Invalid Redis config ({sanitized}): {err}"))?;

        let ping_res = tokio::time::timeout(Duration::from_secs(5), async {
            let mut conn = pool.get().await?;
            let _: String = deadpool_redis::redis::cmd("PING")
                .query_async(&mut *conn)
                .await?;
            Ok::<(), Box<dyn std::error::Error + Send + Sync>>(())
        })
        .await;

        match ping_res {
            Ok(Ok(())) => {
                tracing::info!("Redis connected successfully ({sanitized})");
                Ok(Self {
                    pool: Some(pool),
                    ttl: cfg.redis_expire_cache,
                })
            }
            Ok(Err(err)) => Err(format!(
                "Failed to initialize Redis cache ({sanitized}): {err}"
            )),
            Err(_) => Err(format!(
                "Failed to initialize Redis cache ({sanitized}): PING timed out after 5s"
            )),
        }
    }

    #[cfg(test)]
    pub(crate) fn noop_for_test(ttl: Duration) -> Self {
        Self { pool: None, ttl }
    }

    pub async fn get_json<T: DeserializeOwned>(&self, key: &str) -> Option<T> {
        let pool = self.pool.as_ref()?;
        let mut conn = pool.get().await.ok()?;
        let raw = conn.get::<_, Option<String>>(key).await.ok()??;
        serde_json::from_str::<T>(&raw).ok()
    }

    pub async fn set_json<T: Serialize>(&self, key: &str, value: &T) {
        self.set_json_with_ttl(key, value, self.ttl).await;
    }

    pub async fn set_json_with_ttl<T: Serialize>(&self, key: &str, value: &T, ttl: Duration) {
        let Some(pool) = &self.pool else {
            return;
        };
        let Ok(raw) = serde_json::to_string(value) else {
            return;
        };

        let ttl_secs = ttl.as_secs().max(1);
        if let Ok(mut conn) = pool.get().await
            && let Err(err) = conn.set_ex::<_, _, ()>(key, raw, ttl_secs).await
        {
            tracing::debug!("Redis set_ex error for {key}: {err}");
        }
    }

    /// Spawns a background task writing `SET abc 123` on startup and every 12 hours
    /// to prevent free-tier Redis instances from inactive deletion.
    pub fn spawn_keepalive(&self) {
        let Some(pool) = self.pool.clone() else {
            return;
        };

        tokio::spawn(async move {
            let mut ticker = tokio::time::interval(REDIS_KEEPALIVE_INTERVAL);
            ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

            loop {
                ticker.tick().await;
                if let Err(err) = write_keepalive(&pool).await {
                    tracing::warn!("Redis keepalive SET {REDIS_KEEPALIVE_KEY} failed: {err}");
                } else {
                    tracing::debug!(
                        "Redis keepalive refreshed ({REDIS_KEEPALIVE_KEY}={REDIS_KEEPALIVE_VALUE})"
                    );
                }
            }
        });
    }
}

async fn write_keepalive(pool: &Pool) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let mut conn = pool.get().await?;
    let _: () = deadpool_redis::redis::cmd("SET")
        .arg(REDIS_KEEPALIVE_KEY)
        .arg(REDIS_KEEPALIVE_VALUE)
        .query_async(&mut *conn)
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn init_fails_fast_when_redis_unreachable() {
        let mut cfg = Config::load().unwrap();
        cfg.redis_url = "redis://127.0.0.1:63999".to_owned();
        let res = CacheManager::init(&cfg).await;
        assert!(res.is_err());
    }

    #[test]
    fn keepalive_constants_and_noop_guard() {
        assert_eq!(REDIS_KEEPALIVE_INTERVAL, Duration::from_secs(43_200));
        assert_eq!(REDIS_KEEPALIVE_KEY, "abc");
        assert_eq!(REDIS_KEEPALIVE_VALUE, "123");
        CacheManager::noop_for_test(Duration::from_secs(60)).spawn_keepalive();
    }
}

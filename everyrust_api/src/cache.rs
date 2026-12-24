use std::{
    fmt,
    time::{Duration, Instant},
};

use anyhow::Context;
use moka::{Expiry, future, ops::compute::Op};
use redis::{AsyncCommands, Script, aio::ConnectionManager};
use serde::{Serialize, de::DeserializeOwned};

use crate::Result;

/// The most bytes that the cache keeps in memory.
const MEMORY: u64 = 64 * 1024 * 1024;

/// Keeps values for some time.
///
/// It is in memory, or in Redis if there is a `REDIS_URL`. With more than one server use
/// Redis, so that they share it.
///
/// ```no_run
/// # use everyrust_api::prelude::*;
/// # use std::time::Duration;
/// # async fn count(db: &Db) -> Result<i64> { Ok(1) }
/// # async fn example(ctx: Ctx) -> Result<()> {
/// let total = ctx
///     .cache
///     .fetch("posts/count", Duration::from_secs(60), || count(&ctx.db))
///     .await?;
/// # Ok(())
/// # }
/// ```
#[derive(Clone)]
pub struct Cache {
    store: Store,
    prefix: String,
}

#[derive(Clone)]
enum Store {
    Memory(future::Cache<String, Entry>),
    Redis(ConnectionManager),
}

#[derive(Clone)]
struct Entry {
    value: Vec<u8>,
    until: Instant,
}

struct Until;

impl Expiry<String, Entry> for Until {
    fn expire_after_create(&self, _: &String, entry: &Entry, now: Instant) -> Option<Duration> {
        Some(entry.until.saturating_duration_since(now))
    }

    fn expire_after_update(
        &self,
        _: &String,
        entry: &Entry,
        now: Instant,
        _: Option<Duration>,
    ) -> Option<Duration> {
        Some(entry.until.saturating_duration_since(now))
    }
}

impl fmt::Debug for Cache {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self.store {
            Store::Memory(_) => "Cache(memory)",
            Store::Redis(_) => "Cache(Redis)",
        })
    }
}

impl Cache {
    pub fn memory() -> Self {
        let cache = future::Cache::builder()
            .weigher(|key: &String, entry: &Entry| {
                u32::try_from(key.len() + entry.value.len()).unwrap_or(u32::MAX)
            })
            .max_capacity(MEMORY)
            .expire_after(Until)
            .build();
        Self {
            store: Store::Memory(cache),
            prefix: String::new(),
        }
    }

    /// Every key starts with `prefix`, so that apps can share a Redis.
    pub async fn redis(url: &str, prefix: &str) -> Result<Self> {
        let client = redis::Client::open(url).context("REDIS_URL is not valid")?;
        let connection = ConnectionManager::new(client)
            .await
            .context("could not connect to Redis")?;
        Ok(Self {
            store: Store::Redis(connection),
            prefix: format!("{prefix}:"),
        })
    }

    fn key(&self, key: &str) -> String {
        format!("{}{key}", self.prefix)
    }

    /// The value, or `None` if there is none or it has another type.
    pub async fn get<T: DeserializeOwned>(&self, key: &str) -> Result<Option<T>> {
        let key = self.key(key);
        let value = match &self.store {
            Store::Memory(cache) => cache.get(&key).await.map(|entry| entry.value),
            Store::Redis(connection) => {
                let value: Option<Vec<u8>> =
                    connection.clone().get(key).await.context("Redis failed")?;
                value
            }
        };
        // After an update of the app, old values can have another shape.
        Ok(value.and_then(|v| serde_json::from_slice(&v).ok()))
    }

    pub async fn set<T: Serialize + Sync>(
        &self,
        key: &str,
        value: &T,
        time: Duration,
    ) -> Result<()> {
        let key = self.key(key);
        let value = serde_json::to_vec(value).context("the value can't be JSON")?;
        match &self.store {
            Store::Memory(cache) => {
                let until = Instant::now() + time;
                cache.insert(key, Entry { value, until }).await;
            }
            Store::Redis(connection) => {
                let () = connection
                    .clone()
                    .pset_ex(key, value, milliseconds(time))
                    .await
                    .context("Redis failed")?;
            }
        }
        Ok(())
    }

    pub async fn delete(&self, key: &str) -> Result<()> {
        let key = self.key(key);
        match &self.store {
            Store::Memory(cache) => cache.invalidate(&key).await,
            Store::Redis(connection) => {
                let () = connection.clone().del(key).await.context("Redis failed")?;
            }
        }
        Ok(())
    }

    /// The value, or the result of `make`, which is then kept for `time`.
    ///
    /// If the cache doesn't work, this logs it and uses `make`. Requests that come at the
    /// same time can each call `make`.
    pub async fn fetch<T, F, Fut>(&self, key: &str, time: Duration, make: F) -> Result<T>
    where
        T: Serialize + DeserializeOwned + Sync,
        F: FnOnce() -> Fut,
        Fut: Future<Output = Result<T>>,
    {
        match self.get(key).await {
            Ok(Some(value)) => return Ok(value),
            Ok(None) => {}
            Err(error) => tracing::warn!(%error, key, "could not read the cache"),
        }
        let value = make().await?;
        if let Err(error) = self.set(key, &value, time).await {
            tracing::warn!(%error, key, "could not write to the cache");
        }
        Ok(value)
    }

    /// Adds one, and returns the new number. The first call starts `time`, and the others
    /// don't make it longer.
    pub async fn increment(&self, key: &str, time: Duration) -> Result<u64> {
        let key = self.key(key);
        match &self.store {
            Store::Memory(cache) => {
                let result = cache
                    .entry(key)
                    .and_compute_with(|old| {
                        let now = Instant::now();
                        let old = old
                            .map(moka::Entry::into_value)
                            .filter(|entry| entry.until > now);
                        let (count, until) = old.map_or((0, now + time), |entry| {
                            let count = serde_json::from_slice::<u64>(&entry.value).unwrap_or(0);
                            (count, entry.until)
                        });
                        let value = (count + 1).to_string().into_bytes();
                        std::future::ready(Op::Put(Entry { value, until }))
                    })
                    .await;
                let entry = result.into_entry().context("the number was not kept")?;
                Ok(serde_json::from_slice(&entry.into_value().value)
                    .context("the number can't be read")?)
            }
            Store::Redis(connection) => {
                // In one step, so that a key can't stay without an end.
                let script = Script::new(
                    "local n = redis.call('INCR', KEYS[1])
                     if n == 1 then redis.call('PEXPIRE', KEYS[1], ARGV[1]) end
                     return n",
                );
                Ok(script
                    .key(key)
                    .arg(milliseconds(time))
                    .invoke_async(&mut connection.clone())
                    .await
                    .context("Redis failed")?)
            }
        }
    }

    pub(crate) async fn check(&self) -> Result<()> {
        if let Store::Redis(connection) = &self.store {
            let () = redis::cmd("PING")
                .query_async(&mut connection.clone())
                .await
                .context("Redis failed")?;
        }
        Ok(())
    }
}

fn milliseconds(time: Duration) -> u64 {
    u64::try_from(time.as_millis()).unwrap_or(u64::MAX).max(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn behaves(cache: Cache) {
        let short = Duration::from_millis(150);
        let long = Duration::from_mins(1);
        cache.set("a", &vec![1, 2], long).await.unwrap();
        assert_eq!(cache.get("a").await.unwrap(), Some(vec![1, 2]));
        assert_eq!(cache.get::<String>("a").await.unwrap(), None);
        cache.delete("a").await.unwrap();
        assert_eq!(cache.get::<Vec<i32>>("a").await.unwrap(), None);

        for expected in ["first", "first"] {
            let got: String = cache
                .fetch("b", long, || async { Ok(expected.to_owned()) })
                .await
                .unwrap();
            assert_eq!(got, "first");
        }
        let got: String = cache
            .fetch("b", long, || async { Ok("second".to_owned()) })
            .await
            .unwrap();
        assert_eq!(got, "first");
        cache.delete("b").await.unwrap();

        cache.set("c", &1, short).await.unwrap();
        for n in 1..=3 {
            assert_eq!(cache.increment("n", short).await.unwrap(), n);
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        tokio::time::sleep(short).await;
        assert_eq!(cache.get::<i32>("c").await.unwrap(), None);
        assert_eq!(cache.increment("n", short).await.unwrap(), 1);
    }

    #[tokio::test]
    async fn memory() {
        behaves(Cache::memory()).await;
    }

    #[tokio::test]
    async fn counts_every_call_at_the_same_time() {
        let cache = Cache::memory();
        let calls = (0..50).map(|_| {
            let cache = cache.clone();
            tokio::spawn(async move { cache.increment("n", Duration::from_mins(1)).await.unwrap() })
        });
        let mut all = Vec::new();
        for call in calls {
            all.push(call.await.unwrap());
        }
        all.sort_unstable();
        assert_eq!(all, (1..=50).collect::<Vec<_>>());
    }

    /// Needs a Redis: `TEST_REDIS_URL=redis://localhost cargo test`.
    #[tokio::test]
    async fn redis() {
        let Ok(url) = std::env::var("TEST_REDIS_URL") else {
            return;
        };
        let prefix = uuid::Uuid::now_v7().to_string();
        behaves(Cache::redis(&url, &prefix).await.unwrap()).await;
    }
}

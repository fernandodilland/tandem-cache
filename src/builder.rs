use crate::{
    Error, TandemCache,
    shared::{Shared, first_connection},
};
use redis::Client;
use serde::{Serialize, de::DeserializeOwned};
use std::{marker::PhantomData, sync::Arc, time::Duration};

#[derive(Debug, Clone)]
pub struct Settings {
    pub prefix: Arc<str>,
    pub ttl: Duration,
    pub memory_ttl: Duration,
    pub memory_capacity: u64,
    pub unconfirmed_ttl: Duration,
    pub timeout: Duration,
    pub lease: Duration,
    pub patience: Duration,
    pub least_delay: Duration,
    pub hedge_ratio: f64,
    pub heartbeat: Duration,
}

/// The settings of a cache. Created by [`TandemCache::builder`].
#[derive(Debug, Clone)]
#[must_use]
pub struct Builder<V> {
    client: Client,
    settings: Settings,
    value: PhantomData<fn() -> V>,
}

impl<V> Builder<V>
where
    V: Serialize + DeserializeOwned + Send + Sync + 'static,
{
    pub(crate) fn new(client: Client, prefix: &str) -> Self {
        assert!(!prefix.is_empty(), "the prefix cannot be empty");
        Self {
            client,
            settings: Settings {
                prefix: prefix.into(),
                ttl: Duration::from_secs(300),
                memory_ttl: Duration::from_secs(60),
                memory_capacity: 10_000,
                unconfirmed_ttl: Duration::from_secs(1),
                timeout: Duration::from_millis(250),
                lease: Duration::from_secs(10),
                patience: Duration::from_secs(1),
                least_delay: Duration::from_millis(2),
                hedge_ratio: 0.05,
                heartbeat: Duration::from_secs(1),
            },
            value: PhantomData,
        }
    }

    /// How long the server keeps a value. The default is 5 minutes.
    pub fn ttl(mut self, ttl: Duration) -> Self {
        self.settings.ttl = ttl;
        self
    }

    /// The longest that a value stays in memory, which is never longer than it
    /// stays in the server. The default is 1 minute.
    pub fn memory_ttl(mut self, ttl: Duration) -> Self {
        self.settings.memory_ttl = ttl;
        self
    }

    /// How many values fit in memory. The default is 10,000.
    pub fn memory_capacity(mut self, values: u64) -> Self {
        self.settings.memory_capacity = values;
        self
    }

    /// How long a loaded value stays in memory if the server has not confirmed it,
    /// for example because it is unreachable. Meanwhile, changes made by other
    /// processes go unnoticed. The default is 1 second. Zero keeps none.
    pub fn unconfirmed_ttl(mut self, ttl: Duration) -> Self {
        self.settings.unconfirmed_ttl = ttl;
        self
    }

    /// How long to wait for a reply of the server before doing without it. The
    /// default is 250 milliseconds.
    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.settings.timeout = timeout;
        self
    }

    /// The longest that a loader is expected to take. If it takes longer, its value
    /// is returned but not shared. The default is 10 seconds.
    pub fn lease(mut self, lease: Duration) -> Self {
        self.settings.lease = lease;
        self
    }

    /// How long to wait for a value that another process is loading, before
    /// loading it here too. The default is 1 second.
    pub fn patience(mut self, patience: Duration) -> Self {
        self.settings.patience = patience;
        self
    }

    /// The least to wait for the server before loading at the same time. The actual
    /// delay is learned: it is the time within which 95% of the replies arrive. The
    /// default is 2 milliseconds.
    pub fn least_hedge_delay(mut self, delay: Duration) -> Self {
        self.settings.least_delay = delay;
        self
    }

    /// The most loads that may be started early, as a share of the reads that reach
    /// the server. The default is 0.05. Zero disables them.
    ///
    /// # Panics
    ///
    /// Panics unless the ratio is between 0 and 1.
    pub fn hedge_ratio(mut self, ratio: f64) -> Self {
        assert!((0.0..=1.0).contains(&ratio), "the ratio must be 0 to 1");
        self.settings.hedge_ratio = ratio;
        self
    }

    /// How often to check that the server still replies. It limits for how long a
    /// silent network failure can hide a change. The default is 1 second.
    pub fn heartbeat(mut self, interval: Duration) -> Self {
        self.settings.heartbeat = interval;
        self
    }

    /// Connects to the server. If the connection is lost later, it is established
    /// again in the background.
    ///
    /// # Errors
    ///
    /// Returns an error if the server cannot be reached or does not support
    /// [`CLIENT TRACKING`](https://valkey.io/commands/client-tracking/).
    pub async fn connect(self) -> Result<TandemCache<V>, Error> {
        let shared = Shared::new(&self.client, self.settings)?;
        first_connection(&shared).await?;
        Ok(TandemCache::start(shared, true))
    }

    /// Like [`Builder::connect`], but connects in the background, so that an
    /// application can start while the server is down.
    ///
    /// # Errors
    ///
    /// Returns an error if the address of the server is not valid.
    ///
    /// # Panics
    ///
    /// Panics if it is not called from a Tokio runtime.
    pub fn connect_later(self) -> Result<TandemCache<V>, Error> {
        let shared = Shared::new(&self.client, self.settings)?;
        Ok(TandemCache::start(shared, false))
    }
}

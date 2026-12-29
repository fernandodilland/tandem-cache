use crate::{
    Builder, Error, Stats,
    memory::Mark,
    server::{self, Read},
    shared::{Leader, Outcome, Shared, Turn, keep_connected},
    stats::count,
};
use redis::{Client, RedisResult, aio::MultiplexedConnection};
use serde::{Serialize, de::DeserializeOwned};
use std::{fmt, future::Future, sync::Arc, time::Duration};
use tokio::{
    runtime::Handle,
    sync::oneshot,
    task::JoinHandle,
    time::{Instant, timeout, timeout_at},
};

/// A cache in memory and in a Valkey or Redis server. Clones are cheap and share
/// everything.
///
/// ```no_run
/// use std::time::Duration;
/// use tandem_cache::TandemCache;
///
/// # async fn query(id: u32) -> Result<String, std::io::Error> { Ok(String::new()) }
/// # async fn example() -> Result<(), Box<dyn std::error::Error>> {
/// let client = redis::Client::open("redis://127.0.0.1/")?;
/// let names: TandemCache<String> = TandemCache::builder(client, "shop:names:")
///     .ttl(Duration::from_secs(600))
///     .connect()
///     .await?;
///
/// let name = names.get_or_load("7", || query(7)).await?;
/// # Ok(()) }
/// ```
pub struct TandemCache<V: Send + Sync + 'static> {
    handle: Arc<Task<V>>,
}

struct Task<V: Send + Sync + 'static> {
    shared: Arc<Shared<V>>,
    task: JoinHandle<()>,
}

impl<V: Send + Sync + 'static> Drop for Task<V> {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl<V: Send + Sync + 'static> Clone for TandemCache<V> {
    fn clone(&self) -> Self {
        Self {
            handle: Arc::clone(&self.handle),
        }
    }
}

/// A value, for how long it may stay in memory, and the state of the key when it
/// was requested.
type Found<V> = (Arc<V>, Duration, Mark);

impl<V> TandemCache<V>
where
    V: Serialize + DeserializeOwned + Send + Sync + 'static,
{
    /// Starts to configure a cache whose keys begin with `prefix`.
    ///
    /// Only caches with the same type of value should share a prefix, and nothing
    /// else should write keys that begin with it.
    ///
    /// # Panics
    ///
    /// Panics if the prefix is empty, because the server would notify the changes
    /// of every key it has.
    pub fn builder(client: Client, prefix: &str) -> Builder<V> {
        Builder::new(client, prefix)
    }

    pub(crate) fn start(shared: Arc<Shared<V>>, connected: bool) -> Self {
        let task = tokio::spawn(keep_connected(Arc::downgrade(&shared), connected));
        Self {
            handle: Arc::new(Task { shared, task }),
        }
    }

    /// Returns the value from memory or from the server and, if neither has it,
    /// from `load`, which then fills both.
    ///
    /// If several callers ask for the same key at the same time, in this process or
    /// in others, normally only one of them loads it. A failure of the server is
    /// never returned: the value is loaded instead.
    ///
    /// # Errors
    ///
    /// Returns the error of the loader, which is not cached. It is shared by all
    /// the callers of this process that were waiting for it.
    pub async fn get_or_load<F, Fut, E>(&self, key: &str, load: F) -> Result<Arc<V>, Arc<E>>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = Result<V, E>>,
        E: Send + Sync + 'static,
    {
        let shared = &self.handle.shared;
        if let Some(value) = shared.memory.get(key) {
            count(&shared.counters.memory_hits);
            return Ok(value);
        }
        let key: Arc<str> = key.into();
        let leader = loop {
            match shared.turn(&key) {
                Turn::Lead(leader) => break leader,
                Turn::Join(flight) => match flight.outcome().await {
                    Outcome::Value(value) => {
                        count(&shared.counters.joined);
                        return Ok(value);
                    }
                    Outcome::Failed(error) => {
                        if let Ok(error) = error.downcast() {
                            count(&shared.counters.joined);
                            return Err(error);
                        }
                    }
                    Outcome::Abandoned => {}
                },
            }
        };
        // Another caller may have finished just before this one took charge.
        if let Some(value) = shared.memory.get(&key) {
            count(&shared.counters.memory_hits);
            leader.finish(Outcome::Value(Arc::clone(&value)));
            return Ok(value);
        }
        match find(shared, &leader, load).await {
            Ok((value, ttl, mark)) => {
                shared.memory.keep(&key, &value, ttl, mark);
                leader.finish(Outcome::Value(Arc::clone(&value)));
                Ok(value)
            }
            Err(error) => {
                let error = Arc::new(error);
                leader.finish(Outcome::Failed(Arc::clone(&error) as _));
                Err(error)
            }
        }
    }

    /// Returns the value from memory or from the server, or `None` if neither has
    /// it or the server cannot be reached.
    pub async fn get(&self, key: &str) -> Option<Arc<V>> {
        let shared = &self.handle.shared;
        if let Some(value) = shared.memory.get(key) {
            count(&shared.counters.memory_hits);
            return Some(value);
        }
        let mark = shared.memory.mark(key);
        let mut connection = shared.connection()?;
        match server::read(&mut connection, &shared.full_key(key)).await {
            Ok(Some((value, left))) => {
                count(&shared.counters.server_hits);
                let value = Arc::new(value);
                let ttl = left.min(shared.settings.memory_ttl);
                shared.memory.keep(&key.into(), &value, ttl, mark);
                Some(value)
            }
            Ok(None) => None,
            Err(_) => {
                count(&shared.counters.errors);
                None
            }
        }
    }

    /// Stores a value in the server, and makes every process forget the one it had.
    ///
    /// To cache what is in a database, prefer to change the database and then call
    /// [`TandemCache::invalidate`]. With two processes storing at the same time, the
    /// last one to arrive wins, and it may not be the last one that changed the
    /// database.
    ///
    /// # Errors
    ///
    /// Returns an error if the value was not stored. The key is then invalidated as
    /// soon as the server can be reached.
    pub async fn insert(&self, key: &str, value: &V) -> Result<(), Error> {
        let data = server::encode(value).map_err(Error::Serialize)?;
        let ttl = self.handle.shared.settings.ttl;
        self.change(key, async |connection, key| {
            server::overwrite(connection, key, &data, ttl).await
        })
        .await
    }

    /// Makes every process forget the value of a key. Call it after changing the
    /// origin of the data.
    ///
    /// When it returns `Ok`, the server no longer has the value, and the other
    /// processes are about to be notified. A loader that started before the change
    /// cannot store what it read.
    ///
    /// # Errors
    ///
    /// Returns an error if the server did not confirm it. It is sent again as soon
    /// as possible, as long as this cache exists.
    pub async fn invalidate(&self, key: &str) -> Result<(), Error> {
        self.change(key, async |connection, key| {
            server::invalidate(connection, key).await
        })
        .await
    }

    async fn change(
        &self,
        key: &str,
        command: impl AsyncFnOnce(&mut MultiplexedConnection, &str) -> RedisResult<()>,
    ) -> Result<(), Error> {
        let shared = &self.handle.shared;
        let name: Arc<str> = key.into();
        // Also if this call is cancelled half way.
        let mut unconfirmed = Unconfirmed(shared, Some(name));
        shared.forget(key);
        let Some(mut connection) = shared.connection() else {
            return Err(Error::Disconnected);
        };
        let result = command(&mut connection, &shared.full_key(key)).await;
        // Again, because the old value may have been read in the meantime.
        shared.forget(key);
        if let Err(error) = result {
            count(&shared.counters.errors);
            return Err(error.into());
        }
        unconfirmed.1 = None;
        Ok(())
    }

    /// What the cache has done so far.
    #[must_use]
    pub fn stats(&self) -> Stats {
        self.handle.shared.counters.read()
    }

    /// Whether the server can be reached. Without it, the cache works with what it
    /// has in memory and with the loaders.
    #[must_use]
    pub fn is_connected(&self) -> bool {
        self.handle.shared.connection().is_some()
    }
}

struct Unconfirmed<'a, V: Send + Sync + 'static>(&'a Shared<V>, Option<Arc<str>>);

impl<V: Send + Sync + 'static> Drop for Unconfirmed<'_, V> {
    fn drop(&mut self) {
        if let Some(key) = &self.1 {
            self.0.postpone(key);
        }
    }
}

/// The right to store a value. If it is not used, it is given back.
struct Lease<V: Send + Sync + 'static> {
    shared: Arc<Shared<V>>,
    connection: MultiplexedConnection,
    key: String,
    token: Vec<u8>,
}

impl<V: Serialize + Send + Sync + 'static> Lease<V> {
    /// Stores the value in the background.
    fn store(mut self, value: &V) {
        let Ok(data) = server::encode(value) else {
            count(&self.shared.counters.errors);
            return;
        };
        let token = std::mem::take(&mut self.token);
        let (shared, key) = (Arc::clone(&self.shared), std::mem::take(&mut self.key));
        let mut connection = self.connection.clone();
        tokio::spawn(async move {
            let ttl = shared.settings.ttl;
            let stored = server::store(&mut connection, &key, &token, &data, ttl).await;
            if stored.is_err() {
                count(&shared.counters.errors);
            }
        });
    }
}

impl<V: Send + Sync + 'static> Drop for Lease<V> {
    fn drop(&mut self) {
        if self.token.is_empty() {
            return;
        }
        if let Ok(runtime) = Handle::try_current() {
            let mut connection = self.connection.clone();
            let (key, token) = (
                std::mem::take(&mut self.key),
                std::mem::take(&mut self.token),
            );
            runtime.spawn(async move { server::discard(&mut connection, &key, &token).await });
        }
    }
}

enum Reply<V: Send + Sync + 'static> {
    Hit(Arc<V>, Duration),
    Leased(Lease<V>),
    Busy,
    Failed,
}

/// Asks the server in a task of its own, so that a lease is given back even if
/// nobody is waiting for it any more.
fn ask<V>(
    shared: &Arc<Shared<V>>,
    mut connection: MultiplexedConnection,
    key: &str,
) -> oneshot::Receiver<Reply<V>>
where
    V: Serialize + DeserializeOwned + Send + Sync + 'static,
{
    let (sender, receiver) = oneshot::channel();
    let (shared, key) = (Arc::clone(shared), shared.full_key(key));
    tokio::spawn(async move {
        let token = server::token();
        let start = Instant::now();
        let settings = &shared.settings;
        let read = server::read_or_lease(&mut connection, &key, &token, settings.lease).await;
        shared.hedge.record(start.elapsed());
        let reply = match read {
            Ok(Read::Hit(value, left)) => {
                Reply::Hit(Arc::new(value), left.min(settings.memory_ttl))
            }
            Ok(Read::Leased) => Reply::Leased(Lease {
                shared: Arc::clone(&shared),
                connection,
                key,
                token,
            }),
            Ok(Read::Busy) => Reply::Busy,
            Err(_) => {
                count(&shared.counters.errors);
                Reply::Failed
            }
        };
        // If nobody is waiting, this drops the lease.
        drop(sender.send(reply));
    });
    receiver
}

async fn find<V, F, Fut, E>(
    shared: &Arc<Shared<V>>,
    leader: &Leader<V>,
    load: F,
) -> Result<Found<V>, E>
where
    V: Serialize + DeserializeOwned + Send + Sync + 'static,
    F: FnOnce() -> Fut,
    Fut: Future<Output = Result<V, E>>,
{
    let brief = shared.settings.unconfirmed_ttl;
    let load = || {
        count(&shared.counters.loads);
        load()
    };
    let deadline = Instant::now() + shared.settings.patience;
    loop {
        leader.flight.waits(false);
        let mark = shared.memory.mark(&leader.key);
        let Some(connection) = shared.connection() else {
            return Ok((Arc::new(load().await?), brief, mark));
        };
        let mut reply = ask(shared, connection, &leader.key);
        let reply = match timeout(shared.hedge.delay(), &mut reply).await {
            Ok(reply) => reply,
            Err(_) if shared.hedge.spend() => {
                return race(shared, reply, load(), mark).await;
            }
            Err(_) => reply.await,
        };
        match reply.unwrap_or(Reply::Failed) {
            Reply::Hit(value, ttl) => {
                count(&shared.counters.server_hits);
                return Ok((value, ttl, mark));
            }
            Reply::Leased(lease) => {
                let value = Arc::new(load().await?);
                lease.store(&value);
                return Ok((value, brief, mark));
            }
            Reply::Busy => {
                // The server notifies when the other process stores the value.
                leader.flight.waits(true);
                let changed = timeout_at(deadline, shared.memory.changed(&leader.key, mark)).await;
                if changed.is_ok() {
                    continue;
                }
                leader.flight.waits(false);
            }
            Reply::Failed => {}
        }
        let mark = shared.memory.mark(&leader.key);
        return Ok((Arc::new(load().await?), brief, mark));
    }
}

/// The server is taking longer than usual: whoever finishes first wins.
///
/// The loaded value is not stored in the server. The loader started without a
/// lease, so what it read may be older than the last change.
async fn race<V, E>(
    shared: &Shared<V>,
    mut reply: oneshot::Receiver<Reply<V>>,
    load: impl Future<Output = Result<V, E>>,
    mark: Mark,
) -> Result<Found<V>, E>
where
    V: Send + Sync + 'static,
{
    count(&shared.counters.hedges);
    let mut load = std::pin::pin!(load);
    let mut replied = false;
    // Kept until the end, so that others wait for a change instead of loading.
    let mut lease = None;
    let hit = |value, ttl| {
        count(&shared.counters.server_hits);
        Ok((value, ttl, mark))
    };
    let loaded = loop {
        tokio::select! {
            biased;
            answer = &mut reply, if !replied => match answer {
                Ok(Reply::Hit(value, ttl)) => return hit(value, ttl),
                Ok(Reply::Leased(granted)) => (replied, lease) = (true, Some(granted)),
                _ => replied = true,
            },
            loaded = &mut load => break loaded,
        }
    };
    drop(lease);
    match loaded {
        Ok(value) => {
            if !replied {
                count(&shared.counters.hedges_won);
            }
            Ok((Arc::new(value), shared.settings.unconfirmed_ttl, mark))
        }
        Err(error) => {
            if !replied && let Ok(Reply::Hit(value, ttl)) = reply.await {
                return hit(value, ttl);
            }
            Err(error)
        }
    }
}

impl<V: Send + Sync + 'static> fmt::Debug for TandemCache<V> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // The client may contain a password.
        f.debug_struct("TandemCache")
            .field("prefix", &self.handle.shared.settings.prefix)
            .field("stats", &self.handle.shared.counters.read())
            .finish_non_exhaustive()
    }
}

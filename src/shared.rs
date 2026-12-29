//! The state of a cache, and the task that keeps it connected.
use crate::{
    Error,
    builder::Settings,
    delay::Hedge,
    memory::{Memory, lock},
    server,
    stats::{Counters, count},
};
use redis::{
    AsyncConnectionConfig, Client, ProtocolVersion, PushInfo, PushKind, RedisResult, Value,
    aio::MultiplexedConnection,
};
use std::{
    any::Any,
    collections::{HashMap, HashSet},
    sync::{
        Arc, Mutex, OnceLock, Weak,
        atomic::{AtomicBool, Ordering::SeqCst},
    },
    time::Duration,
};
use tokio::{
    sync::Notify,
    time::{sleep, timeout},
};

/// The most invalidations that are remembered while there is no connection.
const MOST_PENDING: usize = 65_536;
const FIRST_RETRY: Duration = Duration::from_millis(50);
const LAST_RETRY: Duration = Duration::from_secs(5);

pub struct Shared<V> {
    pub settings: Settings,
    pub memory: Memory<V>,
    pub hedge: Hedge,
    pub counters: Counters,
    client: Client,
    /// The reads in progress in this process, by key.
    flights: Mutex<HashMap<Arc<str>, Arc<Flight<V>>>>,
    link: Mutex<Link>,
    lost: Notify,
    /// Invalidations that the server has not received.
    pending: Mutex<HashSet<Arc<str>>>,
}

#[derive(Default)]
struct Link {
    connection: Option<MultiplexedConnection>,
    /// Which connection this is, to ignore news about older ones.
    number: u64,
    /// The last connection that is known to have been lost.
    lost: u64,
}

/// One read that several callers wait for.
pub struct Flight<V> {
    outcome: OnceLock<Outcome<V>>,
    finished: Notify,
    /// It only waits for another process, so a change does not make it outdated.
    waiting: AtomicBool,
}

pub enum Outcome<V> {
    Value(Arc<V>),
    Failed(Arc<dyn Any + Send + Sync>),
    /// The caller in charge was cancelled.
    Abandoned,
}

impl<V> Clone for Outcome<V> {
    fn clone(&self) -> Self {
        match self {
            Self::Value(value) => Self::Value(Arc::clone(value)),
            Self::Failed(error) => Self::Failed(Arc::clone(error)),
            Self::Abandoned => Self::Abandoned,
        }
    }
}

impl<V> Flight<V> {
    pub fn waits(&self, waiting: bool) {
        self.waiting.store(waiting, SeqCst);
    }

    pub async fn outcome(&self) -> Outcome<V> {
        let mut finished = std::pin::pin!(self.finished.notified());
        finished.as_mut().enable();
        if let Some(outcome) = self.outcome.get() {
            return outcome.clone();
        }
        finished.await;
        self.outcome.get().cloned().unwrap_or(Outcome::Abandoned)
    }
}

/// In charge of a flight. If it is dropped, somebody else takes over.
pub struct Leader<V: Send + Sync + 'static> {
    shared: Arc<Shared<V>>,
    pub key: Arc<str>,
    pub flight: Arc<Flight<V>>,
}

impl<V: Send + Sync + 'static> Leader<V> {
    pub fn finish(self, outcome: Outcome<V>) {
        self.end(outcome);
    }

    fn end(&self, outcome: Outcome<V>) {
        let mut flights = lock(&self.shared.flights);
        if flights
            .get(&self.key)
            .is_some_and(|f| Arc::ptr_eq(f, &self.flight))
        {
            flights.remove(&self.key);
        }
        drop(flights);
        let _ = self.flight.outcome.set(outcome);
        self.flight.finished.notify_waiters();
    }
}

impl<V: Send + Sync + 'static> Drop for Leader<V> {
    fn drop(&mut self) {
        self.end(Outcome::Abandoned);
    }
}

pub enum Turn<V: Send + Sync + 'static> {
    Lead(Leader<V>),
    Join(Arc<Flight<V>>),
}

impl<V: Send + Sync + 'static> Shared<V> {
    pub fn new(client: &Client, settings: Settings) -> RedisResult<Arc<Self>> {
        // Notices of changes need version 3 of the protocol.
        let info = client.get_connection_info().clone();
        let protocol = info
            .redis_settings()
            .clone()
            .set_protocol(ProtocolVersion::RESP3);
        Ok(Arc::new(Self {
            client: Client::open(info.set_redis_settings(protocol))?,
            memory: Memory::new(settings.memory_capacity),
            hedge: Hedge::new(settings.least_delay, settings.hedge_ratio),
            counters: Counters::default(),
            flights: Mutex::default(),
            link: Mutex::default(),
            lost: Notify::new(),
            pending: Mutex::default(),
            settings,
        }))
    }

    pub fn full_key(&self, key: &str) -> String {
        [&self.settings.prefix, key].concat()
    }

    pub fn connection(&self) -> Option<MultiplexedConnection> {
        lock(&self.link).connection.clone()
    }

    pub fn turn(self: &Arc<Self>, key: &Arc<str>) -> Turn<V> {
        let mut flights = lock(&self.flights);
        if let Some(flight) = flights.get(key) {
            return Turn::Join(Arc::clone(flight));
        }
        let flight = Arc::new(Flight {
            outcome: OnceLock::new(),
            finished: Notify::new(),
            waiting: AtomicBool::new(false),
        });
        flights.insert(Arc::clone(key), Arc::clone(&flight));
        Turn::Lead(Leader {
            shared: Arc::clone(self),
            key: Arc::clone(key),
            flight,
        })
    }

    /// Forgets the value of a key, including the one that is being read.
    pub fn forget(&self, key: &str) {
        let mut flights = lock(&self.flights);
        if let Some(flight) = flights.get(key) {
            // Whoever asks from now on must not get the outcome of a read that
            // started before the change.
            if !flight.waiting.load(SeqCst) {
                flights.remove(key);
            }
        }
        drop(flights);
        self.memory.remove(key);
    }

    fn forget_all(&self) {
        lock(&self.flights).clear();
        self.memory.clear();
    }

    fn receive(&self, number: u64, push: &PushInfo) {
        match (&push.kind, push.data.first()) {
            (PushKind::Invalidate, Some(Value::Array(keys))) => {
                for key in keys {
                    let Value::BulkString(key) = key else {
                        continue;
                    };
                    let key = std::str::from_utf8(key).ok();
                    if let Some(key) = key.and_then(|k| k.strip_prefix(&*self.settings.prefix)) {
                        count(&self.counters.notices);
                        self.forget(key);
                    }
                }
            }
            // The server was emptied.
            (PushKind::Invalidate, _) => {
                count(&self.counters.notices);
                self.forget_all();
            }
            (PushKind::Disconnection, _) => self.disconnect(number),
            _ => {}
        }
    }

    /// Without a connection there are no notices, so nothing in memory can be
    /// trusted any more.
    fn disconnect(&self, number: u64) {
        let mut link = lock(&self.link);
        link.lost = link.lost.max(number);
        if link.number == number && link.connection.take().is_some() {
            drop(link);
            self.forget_all();
            self.lost.notify_one();
        }
    }

    async fn connect(self: &Arc<Self>) -> Result<(), Error> {
        let number = {
            let mut link = lock(&self.link);
            link.number += 1;
            link.number
        };
        let weak = Arc::downgrade(self);
        let config = AsyncConnectionConfig::new()
            .set_connection_timeout(Some(Duration::from_secs(5)))
            .set_response_timeout(Some(self.settings.timeout))
            .set_push_sender(move |push: PushInfo| {
                let shared = weak.upgrade().ok_or(())?;
                shared.receive(number, &push);
                Ok::<(), ()>(())
            });
        let mut connection = self
            .client
            .get_multiplexed_async_connection_with_config(&config)
            .await?;
        redis::cmd("CLIENT")
            .arg(&["TRACKING", "ON", "BCAST", "PREFIX", &self.settings.prefix])
            .arg("NOLOOP")
            .exec_async(&mut connection)
            .await?;
        // Before anybody reads what these should have deleted.
        self.send_pending(&mut connection).await?;

        // Changes made before the notices began may have been missed.
        self.forget_all();
        let mut link = lock(&self.link);
        if link.lost >= number {
            return Err(Error::Disconnected);
        }
        link.connection = Some(connection);
        count(&self.counters.connections);
        Ok(())
    }

    pub fn postpone(&self, key: &Arc<str>) {
        let mut pending = lock(&self.pending);
        if pending.len() < MOST_PENDING {
            pending.insert(Arc::clone(key));
        }
    }

    async fn send_pending(&self, connection: &mut MultiplexedConnection) -> RedisResult<()> {
        loop {
            let Some(key) = lock(&self.pending).iter().next().cloned() else {
                return Ok(());
            };
            server::invalidate(connection, &self.full_key(&key)).await?;
            lock(&self.pending).remove(&key);
        }
    }

    /// Whether the server still replies.
    async fn beat(&self) -> bool {
        let Some(mut connection) = self.connection() else {
            return false;
        };
        let result = async {
            self.send_pending(&mut connection).await?;
            redis::cmd("PING").exec_async(&mut connection).await
        };
        result.await.is_ok()
    }
}

/// Keeps the cache connected until it is dropped. The first attempt has already
/// been made, if `connected`.
pub async fn keep_connected<V: Send + Sync + 'static>(weak: Weak<Shared<V>>, mut connected: bool) {
    let mut wait = FIRST_RETRY;
    loop {
        let Some(shared) = weak.upgrade() else { return };
        if connected {
            wait = FIRST_RETRY;
            let _ = timeout(shared.settings.heartbeat, shared.lost.notified()).await;
            if !shared.beat().await {
                let number = lock(&shared.link).number;
                shared.disconnect(number);
                connected = false;
            }
        } else if shared.connect().await.is_ok() {
            connected = true;
        } else {
            drop(shared);
            sleep(wait).await;
            wait = (wait * 2).min(LAST_RETRY);
        }
    }
}

pub async fn first_connection<V: Send + Sync + 'static>(
    shared: &Arc<Shared<V>>,
) -> Result<(), Error> {
    shared.connect().await
}

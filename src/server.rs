//! What is stored in the server, and the commands that read and change it.
//!
//! A key holds either `V` and the value as JSON, or `L` and a token. The latter is
//! a lease: whoever placed it is loading the value, and may only store it while the
//! lease is still there. Any change in between replaces the lease, so a value that
//! was read from the origin before the change never overwrites it.
use redis::{RedisResult, Script, aio::MultiplexedConnection};
use serde::{Serialize, de::DeserializeOwned};
use std::{
    hash::{BuildHasher, RandomState},
    sync::{
        LazyLock,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

/// In milliseconds. The server rejects expiries that are too far away.
const CENTURY: u64 = 3_155_760_000_000;

static STORE: LazyLock<Script> = LazyLock::new(|| {
    Script::new(
        "if redis.call('GET', KEYS[1]) == ARGV[1] then \
         redis.call('SET', KEYS[1], ARGV[2], 'PX', ARGV[3]) return 1 end return 0",
    )
});
static DISCARD: LazyLock<Script> = LazyLock::new(|| {
    Script::new(
        "if redis.call('GET', KEYS[1]) == ARGV[1] then \
         return redis.call('DEL', KEYS[1]) end return 0",
    )
});

pub enum Read<V> {
    /// The value, and for how long the server will keep it.
    Hit(V, Duration),
    /// Nobody has the value, and this process may now store it.
    Leased,
    /// Another process is loading it.
    Busy,
}

/// A lease that nobody else can have.
pub fn token() -> Vec<u8> {
    static PROCESS: LazyLock<RandomState> = LazyLock::new(RandomState::new);
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    format!("L{:016x}{n:x}", PROCESS.hash_one("tandem-cache")).into_bytes()
}

pub fn encode<V: Serialize>(value: &V) -> serde_json::Result<Vec<u8>> {
    let mut data = vec![b'V'];
    serde_json::to_writer(&mut data, value)?;
    Ok(data)
}

fn decode<V: DeserializeOwned>(data: &[u8]) -> Option<V> {
    serde_json::from_slice(data.strip_prefix(b"V")?).ok()
}

pub fn millis(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).map_or(CENTURY, |ms| ms.clamp(1, CENTURY))
}

fn remaining(pttl: i64) -> Duration {
    match pttl {
        // Another application wrote it without an expiry.
        -1 => Duration::from_millis(CENTURY),
        _ => Duration::from_millis(u64::try_from(pttl).unwrap_or(0)),
    }
}

/// Reads the value or, if there is none, places a lease, in one round trip.
///
/// `SET` rather than a script, because the server does not tell a connection about
/// its own commands, but it does about its scripts.
pub async fn read_or_lease<V: DeserializeOwned>(
    connection: &mut MultiplexedConnection,
    key: &str,
    token: &[u8],
    lease: Duration,
) -> RedisResult<Read<V>> {
    for _ in 0..2 {
        let mut pipe = redis::pipe();
        pipe.cmd("SET").arg(key).arg(token);
        pipe.arg("NX").arg("GET").arg("PX").arg(millis(lease));
        pipe.cmd("PTTL").arg(key);
        let (data, pttl): (Option<Vec<u8>>, i64) = pipe.query_async(connection).await?;
        let Some(data) = data else {
            return Ok(Read::Leased);
        };
        if data.starts_with(b"L") {
            return Ok(Read::Busy);
        }
        if let Some(value) = decode(&data) {
            return Ok(Read::Hit(value, remaining(pttl)));
        }
        // Written by an older version of the application, with another shape.
        discard(connection, key, &data).await?;
    }
    Ok(Read::Busy)
}

pub async fn read<V: DeserializeOwned>(
    connection: &mut MultiplexedConnection,
    key: &str,
) -> RedisResult<Option<(V, Duration)>> {
    let mut pipe = redis::pipe();
    pipe.cmd("GET").arg(key).cmd("PTTL").arg(key);
    let (data, pttl): (Option<Vec<u8>>, i64) = pipe.query_async(connection).await?;
    Ok(data
        .and_then(|data| decode(&data))
        .map(|value| (value, remaining(pttl))))
}

/// Replaces a lease with the value. Does nothing if the lease is gone.
pub async fn store(
    connection: &mut MultiplexedConnection,
    key: &str,
    token: &[u8],
    data: &[u8],
    ttl: Duration,
) -> RedisResult<()> {
    let mut script = STORE.prepare_invoke();
    script.key(key).arg(token).arg(data).arg(millis(ttl));
    script.invoke_async(connection).await
}

/// Deletes the key if it still holds exactly `data`.
pub async fn discard(
    connection: &mut MultiplexedConnection,
    key: &str,
    data: &[u8],
) -> RedisResult<()> {
    let mut script = DISCARD.prepare_invoke();
    script.key(key).arg(data);
    script.invoke_async(connection).await
}

pub async fn overwrite(
    connection: &mut MultiplexedConnection,
    key: &str,
    data: &[u8],
    ttl: Duration,
) -> RedisResult<()> {
    let mut set = redis::cmd("SET");
    set.arg(key).arg(data).arg("PX").arg(millis(ttl));
    set.exec_async(connection).await
}

/// Deletes the key and notifies everybody, even if it did not exist: a process may
/// have in memory a value that never reached the server.
pub async fn invalidate(connection: &mut MultiplexedConnection, key: &str) -> RedisResult<()> {
    let mut both = redis::pipe();
    both.atomic();
    both.cmd("SET").arg(key).arg("").ignore();
    both.cmd("DEL").arg(key).ignore();
    both.exec_async(connection).await
}

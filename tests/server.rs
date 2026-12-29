//! The cache against a real server.
//!
//! ```sh
//! VALKEY_SERVER=/usr/bin/valkey-server cargo test --test server -- --ignored
//! ```
#[path = "support/proxy.rs"]
mod proxy;
#[allow(dead_code)]
mod support;

use proxy::Proxy;
use std::{
    convert::Infallible,
    future::{Future, Ready, ready},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering::SeqCst},
    },
    time::Duration,
};
use support::{Reply, Server};
use tandem_cache::{Builder, TandemCache};
use tokio::time::{Instant, sleep, timeout};

const MS: fn(u64) -> Duration = Duration::from_millis;

fn builder(url: &str) -> Builder<u64> {
    let client = redis::Client::open(url).unwrap();
    // Some machines that run these tests are slow at times.
    TandemCache::builder(client, "n:").timeout(Duration::from_secs(5))
}

async fn connect(url: &str) -> TandemCache<u64> {
    builder(url).hedge_ratio(0.0).connect().await.unwrap()
}

fn ok(value: u64) -> Ready<Result<u64, Infallible>> {
    ready(Ok(value))
}

async fn never() -> Result<u64, Infallible> {
    panic!("nothing had to be loaded")
}

async fn until<F: Future<Output = bool>>(what: &str, mut condition: impl FnMut() -> F) {
    let start = Instant::now();
    while !condition().await {
        assert!(start.elapsed() < Duration::from_secs(10), "{what}");
        sleep(MS(2)).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a server"]
async fn a_value_is_loaded_once_by_all_processes() {
    let server = Server::start();
    let caches = [connect(&server.url()).await, connect(&server.url()).await];
    let loads = Arc::new(AtomicU64::new(0));
    let start = Instant::now();
    let tasks: Vec<_> = (0..200)
        .map(|i| {
            let (cache, loads) = (caches[i % 2].clone(), Arc::clone(&loads));
            tokio::spawn(async move {
                let load = async || {
                    loads.fetch_add(1, SeqCst);
                    sleep(MS(200)).await;
                    ok(5).await
                };
                *cache.get_or_load("a", load).await.unwrap()
            })
        })
        .collect();
    for task in tasks {
        assert_eq!(task.await.unwrap(), 5);
    }
    assert_eq!(loads.load(SeqCst), 1);
    // The other process was notified, instead of waiting for its patience to end.
    assert!(start.elapsed() < MS(900), "{:?}", start.elapsed());

    // From then on, both have it in memory.
    for cache in &caches {
        until("in memory", async || {
            let before = cache.stats().memory_hits;
            assert_eq!(*cache.get_or_load("a", never).await.unwrap(), 5);
            cache.stats().memory_hits > before
        })
        .await;
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a server"]
async fn a_change_reaches_the_memory_of_the_others() {
    let mut server = Server::start();
    let (a, b) = (connect(&server.url()).await, connect(&server.url()).await);
    a.insert("k", &1).await.unwrap();
    for cache in [&a, &b] {
        assert_eq!(cache.get("k").await.as_deref(), Some(&1));
        assert_eq!(cache.get("k").await.as_deref(), Some(&1));
        assert_eq!(cache.stats().memory_hits, 1);
    }
    a.insert("k", &2).await.unwrap();
    assert_eq!(a.get("k").await.as_deref(), Some(&2));
    until("the new value", async || {
        b.get("k").await.as_deref() == Some(&2)
    })
    .await;

    b.invalidate("k").await.unwrap();
    assert_eq!(b.get("k").await, None);
    until("no value", async || a.get("k").await.is_none()).await;

    a.insert("k", &3).await.unwrap();
    assert_eq!(b.get("k").await.as_deref(), Some(&3));
    server.send(&["FLUSHALL"]);
    until("an empty server", async || b.get("k").await.is_none()).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a server"]
async fn a_loader_cannot_store_what_it_read_before_a_change() {
    let mut server = Server::start();
    let (a, b) = (connect(&server.url()).await, connect(&server.url()).await);
    for (changer, key) in [(&a, "same"), (&b, "other")] {
        let slow = {
            let a = a.clone();
            tokio::spawn(async move {
                let load = async || {
                    sleep(MS(300)).await;
                    ok(1).await
                };
                *a.get_or_load(key, load).await.unwrap()
            })
        };
        sleep(MS(100)).await;
        changer.invalidate(key).await.unwrap();
        sleep(MS(50)).await;
        // Whoever asks after the change does not get the value from before.
        for cache in [&a, &b] {
            assert_eq!(*cache.get_or_load(key, || ok(2)).await.unwrap(), 2);
        }
        assert_eq!(slow.await.unwrap(), 1);
        sleep(MS(100)).await;
        for cache in [&a, &b] {
            assert_eq!(*cache.get_or_load(key, never).await.unwrap(), 2);
        }
        let stored = server.send(&["GET", &format!("n:{key}")]);
        assert_eq!(stored, Reply::Text("V2".into()));
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a server"]
async fn a_slow_server_does_not_hold_anybody_back() {
    let server = Server::start();
    let proxy = Proxy::start(server.url()[8..].trim_end_matches('/').into()).await;
    let cache = builder(&proxy.url()).connect().await.unwrap();
    for key in 0..100 {
        cache.insert(&key.to_string(), &key).await.unwrap();
        cache.get(&key.to_string()).await.unwrap();
    }
    proxy.delay(MS(1000));
    let start = Instant::now();
    assert_eq!(*cache.get_or_load("new", || ok(9)).await.unwrap(), 9);
    assert!(start.elapsed() < MS(500), "{:?}", start.elapsed());
    let stats = cache.stats();
    assert_eq!((stats.hedges, stats.hedges_won), (1, 1));

    // If the origin is even slower, the server wins.
    let load = async || {
        sleep(Duration::from_secs(20)).await;
        ok(0).await
    };
    cache.insert("stored", &4).await.unwrap();
    let read = timeout(Duration::from_secs(10), cache.get_or_load("stored", load));
    assert_eq!(*read.await.unwrap().unwrap(), 4);
    assert_eq!(cache.stats().hedges_won, 1);
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a server"]
async fn it_works_without_the_server_and_recovers() {
    let mut server = Server::start();
    let proxy = Proxy::start(server.url()[8..].trim_end_matches('/').into()).await;
    let cache = connect(&proxy.url()).await;
    cache.insert("k", &1).await.unwrap();
    assert_eq!(cache.get("k").await.as_deref(), Some(&1));

    proxy.cut();
    until("a lost connection", async || !cache.is_connected()).await;
    // What was in memory may be outdated.
    assert_eq!(cache.get("k").await, None);
    assert_eq!(*cache.get_or_load("k", || ok(2)).await.unwrap(), 2);
    assert_eq!(*cache.get_or_load("k", never).await.unwrap(), 2);
    assert!(cache.invalidate("k").await.is_err());
    assert_eq!(*cache.get_or_load("k", || ok(3)).await.unwrap(), 3);
    let stored = server.send(&["GET", "n:k"]);
    assert_eq!(stored, Reply::Text("V1".into()));

    proxy.repair();
    until("a new connection", async || cache.is_connected()).await;
    // The invalidation arrives before anybody can read the old value.
    assert_eq!(*cache.get_or_load("k", || ok(4)).await.unwrap(), 4);
    assert_eq!(cache.stats().connections, 2);
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a server"]
async fn it_can_start_before_the_server() {
    let server = Server::start();
    let proxy = Proxy::start(server.url()[8..].trim_end_matches('/').into()).await;
    proxy.cut();
    assert!(builder(&proxy.url()).connect().await.is_err());
    let cache = builder(&proxy.url()).connect_later().unwrap();
    assert_eq!(*cache.get_or_load("k", || ok(1)).await.unwrap(), 1);
    proxy.repair();
    until("a connection", async || cache.is_connected()).await;
    assert_eq!(*cache.get_or_load("k", || ok(2)).await.unwrap(), 2);
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a server"]
async fn errors_are_shared_but_not_cached() {
    let server = Server::start();
    let (a, b) = (connect(&server.url()).await, connect(&server.url()).await);
    let fail = async || {
        sleep(MS(100)).await;
        Err::<u64, _>("broken")
    };
    let (first, second) = tokio::join!(a.get_or_load("k", fail), a.get_or_load("k", fail));
    assert_eq!(
        (*first.unwrap_err(), *second.unwrap_err()),
        ("broken", "broken")
    );
    assert_eq!(a.stats().loads, 1);
    // The lease was given back, so nobody has to wait for it.
    let start = Instant::now();
    assert_eq!(*b.get_or_load("k", || ok(1)).await.unwrap(), 1);
    assert!(start.elapsed() < MS(900), "{:?}", start.elapsed());
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a server"]
async fn a_cancelled_caller_leaves_its_place_to_another() {
    let server = Server::start();
    let (a, b) = (connect(&server.url()).await, connect(&server.url()).await);
    let endless = async || std::future::pending::<Result<u64, Infallible>>().await;
    let cancelled = timeout(MS(200), a.get_or_load("k", endless));
    let waiting = async {
        sleep(MS(50)).await;
        let start = Instant::now();
        let (same, other) =
            tokio::join!(a.get_or_load("k", || ok(1)), b.get_or_load("k", || ok(1)));
        (*same.unwrap(), *other.unwrap(), start.elapsed())
    };
    let (cancelled, (same, other, elapsed)) = tokio::join!(cancelled, waiting);
    assert!(cancelled.is_err());
    assert_eq!((same, other), (1, 1));
    assert!(elapsed < MS(900), "{elapsed:?}");
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a server"]
async fn a_value_with_another_shape_is_replaced() {
    let mut server = Server::start();
    let cache = connect(&server.url()).await;
    for old in ["V\"text\"", "anything", ""] {
        server.send(&["SET", "n:k", old]);
        until("the old value", async || cache.get("k").await.is_none()).await;
        assert_eq!(*cache.get_or_load("k", || ok(7)).await.unwrap(), 7);
        until("the new value", async || server_has(&cache, "k", 7).await).await;
    }
}

async fn server_has(cache: &TandemCache<u64>, key: &str, value: u64) -> bool {
    let hits = cache.stats().server_hits;
    cache.get(key).await.as_deref() == Some(&value) && cache.stats().server_hits > hits
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a server"]
async fn memory_does_not_outlive_the_server() {
    let mut server = Server::start();
    let cache = builder(&server.url()).ttl(MS(400)).connect().await.unwrap();
    cache.insert("k", &1).await.unwrap();
    assert!(cache.get("k").await.is_some());
    sleep(MS(500)).await;
    assert!(cache.get("k").await.is_none());
    // Without any expiry in the server, the limit is that of the memory.
    server.send(&["SET", "n:k", "V2"]);
    assert_eq!(cache.get("k").await.as_deref(), Some(&2));
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a server"]
async fn the_documented_permissions_are_enough() {
    let mut server = Server::start();
    let documentation = include_str!("../src/lib.rs");
    let start = documentation.find("`+set").unwrap() + 1;
    let length = documentation[start..].find('`').unwrap();
    let rules = documentation[start..start + length].replace("//!", "");
    let mut command = vec!["ACL", "SETUSER", "app", "on", ">secret", "~n:*"];
    command.extend(rules.split_whitespace());
    assert_eq!(server.send(&command), Reply::Text("OK".into()));

    let url = server.url().replace("redis://", "redis://app:secret@");
    let cache = connect(&url).await;
    assert_eq!(*cache.get_or_load("k", || ok(1)).await.unwrap(), 1);
    until("stored", async || server_has(&cache, "k", 1).await).await;
    cache.insert("k", &2).await.unwrap();
    cache.invalidate("k").await.unwrap();
    server.send(&["SET", "n:k", "other"]);
    assert_eq!(*cache.get_or_load("k", || ok(3)).await.unwrap(), 3);
    sleep(MS(1500)).await; // A heartbeat.
    assert!(cache.is_connected());
    assert_eq!(cache.stats().errors, 0);
}

/// Several processes change a few keys and read them all the time. Nobody may see
/// a value that had already been replaced long enough ago.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a server"]
async fn nobody_is_left_with_an_old_value() {
    const KEYS: usize = 4;
    const GRACE: Duration = Duration::from_millis(100);
    let server = Server::start();
    let database: Arc<[AtomicU64; KEYS]> = Arc::default();
    let stop = Arc::new(AtomicBool::new(false));
    let mut tasks = Vec::new();
    let mut caches = Vec::new();
    for process in 0..4_u64 {
        let cache = builder(&server.url())
            .least_hedge_delay(Duration::ZERO)
            .hedge_ratio(0.2)
            .connect()
            .await
            .unwrap();
        caches.push(cache.clone());
        for reader in 0..4_u64 {
            let (cache, database, stop) = (cache.clone(), Arc::clone(&database), Arc::clone(&stop));
            tasks.push(tokio::spawn(async move {
                let mut n = process * 31 + reader * 7;
                let mut reads = 0_u64;
                while !stop.load(SeqCst) {
                    n = n.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
                    let k = usize::try_from(n >> 33).unwrap() % KEYS;
                    let key = k.to_string();
                    if (n >> 40) % 64 == 0 {
                        database[k].fetch_add(1, SeqCst);
                        cache.invalidate(&key).await.unwrap();
                    } else {
                        let load = async || {
                            let value = database[k].load(SeqCst);
                            sleep(Duration::from_micros(n >> 50 & 511)).await;
                            ok(value).await
                        };
                        cache.get_or_load(&key, load).await.unwrap();
                        reads += 1;
                    }
                }
                reads
            }));
        }
    }
    sleep(Duration::from_secs(4)).await;
    stop.store(true, SeqCst);
    let mut reads = 0;
    for task in tasks {
        reads += task.await.unwrap();
    }
    assert!(reads > 1_000, "{reads}");
    // Less than `unconfirmed_ttl` would hide a mistake, so what is wrong now is
    // looked for right away, after the last notices arrive.
    sleep(GRACE).await;
    for (k, value) in database.iter().enumerate() {
        let expected = value.load(SeqCst);
        for cache in &caches {
            let seen = cache.get_or_load(&k.to_string(), || ok(expected)).await;
            assert_eq!(*seen.unwrap(), expected);
        }
    }
    assert!(caches.iter().any(|c| c.stats().hedges > 0));
    println!("{reads} reads, {:?}", caches[0].stats());
}

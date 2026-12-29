//! Memory and Valkey or Redis working as one cache.
//!
//! [`TandemCache::get_or_load`] looks for a value in the memory of the process, then
//! in the server, and finally calls your loader:
//!
//! ```no_run
//! use tandem_cache::TandemCache;
//!
//! # #[derive(serde::Serialize, serde::Deserialize)] struct User;
//! # async fn select_user(id: u32) -> Result<User, std::io::Error> { Ok(User) }
//! # async fn update_user(id: u32) -> Result<(), std::io::Error> { Ok(()) }
//! # async fn example() -> Result<(), Box<dyn std::error::Error>> {
//! let client = redis::Client::open("redis://127.0.0.1/")?;
//! let users: TandemCache<User> = TandemCache::builder(client, "app:users:").connect().await?;
//!
//! let user = users.get_or_load("7", || select_user(7)).await?;
//!
//! // After a change, every process forgets the old value.
//! update_user(7).await?;
//! users.invalidate("7").await?;
//! # Ok(()) }
//! ```
//!
//! # How it works
//!
//! - **Memory first.** It takes nanoseconds, against the tenths of a millisecond of
//!   a server on the same network, so there is nothing to gain by asking both.
//! - **The server notifies the changes**, with
//!   [client-side caching](https://valkey.io/topics/client-side-caching/) in
//!   broadcast mode. If the connection is lost, the memory is emptied.
//! - **One loader at a time.** Callers of the same process share one read. Between
//!   processes, the one that loads leaves a lease in the server, and the others
//!   wait for its value.
//! - **An outdated value is never stored.** A change removes the lease, and without
//!   it the loader cannot store what it read before the change.
//! - **A slow server does not hold anybody back.** If it takes longer than 95% of
//!   its recent replies, the loader starts too, and whichever finishes first wins.
//!   A budget keeps this from overloading the origin.
//!
//! # Consistency
//!
//! After [`TandemCache::invalidate`], another process can still return the old value
//! until the notice reaches it, usually in less than a millisecond. If the network
//! fails silently, that lasts until the next [heartbeat](Builder::heartbeat) times
//! out. While the server is unreachable, a loaded value can be outdated for up to
//! [`Builder::unconfirmed_ttl`].
//!
//! # Requirements
//!
//! Valkey, or Redis 7.0 or later, as a single primary. Clusters are not supported,
//! because each node only notifies its own changes. The user needs
//! `+set +get +del +pttl +ping +multi +exec +evalsha +eval +script|load
//! +client|tracking +client|setinfo` on the prefix.
#![cfg_attr(docsrs, feature(doc_cfg))]

mod builder;
mod cache;
mod delay;
mod error;
mod memory;
mod server;
mod shared;
mod stats;

pub use builder::Builder;
pub use cache::TandemCache;
pub use error::Error;
pub use redis;
pub use stats::Stats;

#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct ReadmeDoctests;

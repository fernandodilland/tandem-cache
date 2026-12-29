use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

/// What a cache has done since it was created. See
/// [`TandemCache::stats`](crate::TandemCache::stats).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Stats {
    /// Reads answered from memory.
    pub memory_hits: u64,
    /// Reads answered by the server.
    pub server_hits: u64,
    /// Reads that waited for another one of the same key in this process.
    pub joined: u64,
    /// Times that a loader was started.
    pub loads: u64,
    /// Loads started early because the server was taking longer than usual. They
    /// are included in `loads`.
    pub hedges: u64,
    /// Early loads that finished before the server replied.
    pub hedges_won: u64,
    /// Changes that the server has notified.
    pub notices: u64,
    /// Commands that failed, or took too long.
    pub errors: u64,
    /// Times that the connection has been established.
    pub connections: u64,
}

#[derive(Debug, Default)]
pub struct Counters {
    pub memory_hits: AtomicU64,
    pub server_hits: AtomicU64,
    pub joined: AtomicU64,
    pub loads: AtomicU64,
    pub hedges: AtomicU64,
    pub hedges_won: AtomicU64,
    pub notices: AtomicU64,
    pub errors: AtomicU64,
    pub connections: AtomicU64,
}

pub fn count(counter: &AtomicU64) {
    counter.fetch_add(1, Relaxed);
}

impl Counters {
    pub fn read(&self) -> Stats {
        Stats {
            memory_hits: self.memory_hits.load(Relaxed),
            server_hits: self.server_hits.load(Relaxed),
            joined: self.joined.load(Relaxed),
            loads: self.loads.load(Relaxed),
            hedges: self.hedges.load(Relaxed),
            hedges_won: self.hedges_won.load(Relaxed),
            notices: self.notices.load(Relaxed),
            errors: self.errors.load(Relaxed),
            connections: self.connections.load(Relaxed),
        }
    }
}

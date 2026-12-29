//! The copies kept in this process.
use moka::{Expiry, sync::Cache};
use std::{
    hash::{BuildHasher, RandomState},
    sync::{Arc, Mutex, PoisonError},
    time::{Duration, Instant},
};
use tokio::sync::Notify;

const STRIPES: usize = 1024;

pub struct Memory<V> {
    entries: Cache<Arc<str>, Entry<V>>,
    /// Keys share these by their hash.
    stripes: Box<[Stripe]>,
    hasher: RandomState,
}

#[derive(Default)]
struct Stripe {
    /// How many times its keys have changed. A value that was requested before a
    /// change must not be kept after it.
    changes: Mutex<u64>,
    changed: Notify,
}

struct Entry<V> {
    value: Arc<V>,
    ttl: Duration,
}

impl<V> Clone for Entry<V> {
    fn clone(&self) -> Self {
        Self {
            value: Arc::clone(&self.value),
            ttl: self.ttl,
        }
    }
}

struct PerEntry;

impl<V> Expiry<Arc<str>, Entry<V>> for PerEntry {
    fn expire_after_create(&self, _: &Arc<str>, entry: &Entry<V>, _: Instant) -> Option<Duration> {
        Some(entry.ttl)
    }

    fn expire_after_update(
        &self,
        _: &Arc<str>,
        entry: &Entry<V>,
        _: Instant,
        _: Option<Duration>,
    ) -> Option<Duration> {
        Some(entry.ttl)
    }
}

/// The state of a key at the moment that its value was requested.
#[derive(Clone, Copy)]
pub struct Mark(u64);

impl<V: Send + Sync + 'static> Memory<V> {
    pub fn new(capacity: u64) -> Self {
        Self {
            entries: Cache::builder()
                .max_capacity(capacity)
                .expire_after(PerEntry)
                .build(),
            stripes: (0..STRIPES).map(|_| Stripe::default()).collect(),
            hasher: RandomState::new(),
        }
    }

    pub fn get(&self, key: &str) -> Option<Arc<V>> {
        self.entries.get(key).map(|entry| entry.value)
    }

    #[allow(clippy::cast_possible_truncation)]
    fn stripe(&self, key: &str) -> &Stripe {
        &self.stripes[self.hasher.hash_one(key) as usize % STRIPES]
    }

    /// To be called before requesting a value.
    pub fn mark(&self, key: &str) -> Mark {
        Mark(*lock(&self.stripe(key).changes))
    }

    /// Keeps the value, unless the key has changed since the mark.
    pub fn keep(&self, key: &Arc<str>, value: &Arc<V>, ttl: Duration, mark: Mark) {
        let changes = lock(&self.stripe(key).changes);
        if *changes == mark.0 && !ttl.is_zero() {
            let value = Arc::clone(value);
            self.entries.insert(Arc::clone(key), Entry { value, ttl });
        }
    }

    pub fn remove(&self, key: &str) {
        let stripe = self.stripe(key);
        let mut changes = lock(&stripe.changes);
        *changes += 1;
        self.entries.invalidate(key);
        drop(changes);
        stripe.changed.notify_waiters();
    }

    pub fn clear(&self) {
        // All at once, so that nothing older is added in the meantime.
        let mut all: Vec<_> = self.stripes.iter().map(|s| lock(&s.changes)).collect();
        for changes in &mut all {
            **changes += 1;
        }
        self.entries.invalidate_all();
        drop(all);
        for stripe in &self.stripes {
            stripe.changed.notify_waiters();
        }
    }

    /// Waits until the key changes, if it has not since the mark. It may also return
    /// because of a change in another key.
    pub async fn changed(&self, key: &str, mark: Mark) {
        let stripe = self.stripe(key);
        let mut changed = std::pin::pin!(stripe.changed.notified());
        changed.as_mut().enable();
        if *lock(&stripe.changes) == mark.0 {
            changed.await;
        }
    }
}

pub fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_value_older_than_a_change_is_not_kept() {
        let memory = Memory::new(10);
        let (key, value): (Arc<str>, _) = ("a".into(), Arc::new(1));
        let minute = Duration::from_secs(60);

        let mark = memory.mark(&key);
        memory.remove(&key);
        memory.keep(&key, &value, minute, mark);
        assert_eq!(memory.get("a"), None);

        let mark = memory.mark(&key);
        memory.clear();
        memory.keep(&key, &value, minute, mark);
        assert_eq!(memory.get("a"), None);

        memory.keep(&key, &value, minute, memory.mark(&key));
        assert_eq!(memory.get("a"), Some(Arc::clone(&value)));
        memory.clear();
        assert_eq!(memory.get("a"), None);

        memory.keep(&key, &value, Duration::from_millis(30), memory.mark(&key));
        assert!(memory.get("a").is_some());
        std::thread::sleep(Duration::from_millis(50));
        assert_eq!(memory.get("a"), None);
    }
}

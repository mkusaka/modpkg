//! npm/cacache lib/memoization.js. Callers opt in by passing an instance.
//! Keep memoized data local to the operation rather than sharing a process-
//! global cache across registries or installations.
use crate::entry_index;
use modpkg_ssri::Integrity;
use serde_json::Value;
use std::{
    collections::VecDeque,
    io::Result,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

const COUNT: usize = 500;
pub(crate) const CAPACITY: usize = 50 * 1024 * 1024;
const TTL: Duration = Duration::from_secs(180);

#[derive(Clone, Debug, PartialEq)]
pub struct Record {
    pub entry: Value,
    pub data: Arc<[u8]>,
}

struct Item {
    cache: PathBuf,
    name: String,
    entry: Option<Value>,
    data: Arc<[u8]>,
    created: Instant,
}

/// Most recently used items are at the back. The key includes the cache
/// path and distinguishes digest lookups from named index entries.
#[derive(Default)]
pub struct Memo {
    items: VecDeque<Item>,
    bytes: usize,
}

impl Memo {
    pub(crate) fn invalidate(&mut self, cache: &Path, key: &str) {
        self.take(cache, key, false);
    }
    /// clearMemoized enumerates only live entries before emptying the cache.
    pub fn clear(&mut self) -> Self {
        let mut old = std::mem::take(self);
        let now = Instant::now();
        old.items.retain(|i| now.duration_since(i.created) < TTL);
        old.bytes = old.items.iter().map(|item| item.data.len()).sum();
        old
    }

    fn position(&self, cache: &Path, name: &str, digest: bool) -> Option<usize> {
        // npm memo keys contain the literal cache spelling, including trailing
        // separators and dot components that Path equality would discard.
        self.items.iter().rposition(|item| {
            item.cache.as_os_str() == cache.as_os_str()
                && item.name == name
                && item.entry.is_none() == digest
        })
    }

    fn take(&mut self, cache: &Path, name: &str, digest: bool) -> Option<Item> {
        let pos = self.position(cache, name, digest)?;
        let item = self.items.remove(pos)?;
        self.bytes -= item.data.len();
        Some(item)
    }

    fn push(&mut self, item: Item) {
        if item.data.len() > CAPACITY {
            return;
        }
        self.bytes += item.data.len();
        self.items.push_back(item);
        while self.items.len() > COUNT || self.bytes > CAPACITY {
            self.bytes -= self.items.pop_front().unwrap().data.len();
        }
    }

    fn lookup(&mut self, cache: &Path, name: &str, digest: bool) -> Option<&Item> {
        let pos = self.position(cache, name, digest)?;
        if self.items[pos].created.elapsed() >= TTL {
            self.bytes -= self.items.remove(pos)?.data.len();
            return None;
        }
        // LRU reads promote an entry without renewing its TTL. Repeated
        // hits at the back do not need to move it or account for it again.
        if pos + 1 != self.items.len() {
            let item = self.items.remove(pos)?;
            self.items.push_back(item);
        }
        self.items.back()
    }

    pub(crate) fn store(
        &mut self,
        cache: &Path,
        name: &str,
        entry: Option<Value>,
        data: Arc<[u8]>,
    ) {
        // A write replaces the cached data and renews its age. The literal
        // cache path and key checked by position() can be reused unchanged.
        let (cache, name) = match self.take(cache, name, entry.is_none()) {
            Some(item) => (item.cache, item.name),
            None => (cache.to_owned(), name.to_owned()),
        };
        self.push(Item {
            cache,
            name,
            entry,
            data,
            created: Instant::now(),
        });
    }

    pub(crate) fn remember(&mut self, cache: &Path, entry: &Value, data: Arc<[u8]>) {
        if let (Some(key), Some(sri)) = (entry["key"].as_str(), entry["integrity"].as_str()) {
            self.store(cache, key, Some(entry.clone()), data.clone());
            self.store(cache, sri, None, data);
        }
    }

    pub fn cached(&mut self, cache: &Path, key: &str) -> Option<Record> {
        let item = self.lookup(cache, key, false)?;
        Some(Record {
            entry: item.entry.clone()?,
            data: item.data.clone(),
        })
    }

    pub fn cached_digest(&mut self, cache: &Path, sri: &Integrity) -> Option<Arc<[u8]>> {
        self.cached_digest_key(cache, &sri.to_string())
    }

    pub(crate) fn cached_digest_key(&mut self, cache: &Path, key: &str) -> Option<Arc<[u8]>> {
        Some(self.lookup(cache, key, true)?.data.clone())
    }

    pub fn info(&mut self, cache: &Path, key: &str) -> Result<Option<Value>> {
        if let Some(item) = self.lookup(cache, key, false) {
            return Ok(item.entry.clone());
        }
        entry_index::info(cache, key)
    }

    pub fn get(&mut self, cache: &Path, key: &str) -> Result<Record> {
        self.get_with_size(cache, key, None)
    }

    /// npm/cacache lib/get.js getData checks size only on a disk read.
    pub fn get_with_size(&mut self, cache: &Path, key: &str, size: Option<u64>) -> Result<Record> {
        crate::get_with_size(cache, key, size, Some(self))
    }

    pub fn by_digest(&mut self, cache: &Path, sri: &Integrity) -> Result<Arc<[u8]>> {
        self.by_digest_with_size(cache, sri, None)
    }

    pub fn by_digest_with_size(
        &mut self,
        cache: &Path,
        sri: &Integrity,
        size: Option<u64>,
    ) -> Result<Arc<[u8]>> {
        crate::get_by_digest_with_size(cache, sri, size, Some(self))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    // npm/cacache v21.0.1 test/memoization.js, "can clear out the memoization cache".
    #[test]
    fn clear_excludes_expired_entries_from_the_returned_cache() {
        let cache = Path::new("mycache");
        let mut memo = Memo::default();
        memo.store(cache, "expired", None, Arc::from([0u8, 1]));
        memo.items.back_mut().unwrap().created -= TTL;
        memo.store(cache, "live", None, Arc::from([2u8]));
        let mut old = memo.clear();
        assert_eq!(old.items.len(), 1);
        assert_eq!(old.bytes, 1);
        assert!(old.lookup(cache, "live", true).is_some());
        assert!(memo.items.is_empty());
        assert_eq!(memo.bytes, 0);
    }

    // npm/cacache v21.0.1 lib/memoization.js uses separate key and
    // digest entries in the same LRU, with updateAgeOnGet disabled.
    #[test]
    fn repeated_hits_preserve_record_age_and_accounting() {
        let cache = Path::new("mycache");
        let mut memo = Memo::default();
        let entry = serde_json::json!({"key":"same","integrity":"same"});
        memo.remember(cache, &entry, Arc::from([1u8, 2]));
        let created = memo.items.front().unwrap().created;
        for _ in 0..3 {
            assert_eq!(memo.info(cache, "same").unwrap().as_ref(), Some(&entry));
            assert_eq!(memo.items.back().unwrap().created, created);
            assert_eq!(memo.items.len(), 2);
            assert_eq!(memo.bytes, 4);
        }
        memo.items.back_mut().unwrap().created -= TTL;
        assert!(memo.cached(cache, "same").is_none());
        assert!(memo.lookup(cache, "same", true).is_some());
        assert_eq!(memo.bytes, 2);
    }

    // npm/cacache v21.0.1 lib/memoization.js put.byDigest uses LRU.set.
    // Unlike a cache hit, a replacement starts a fresh TTL and size.
    #[test]
    fn replacement_keeps_key_storage_but_renews_size_and_age() {
        let cache = Path::new("mycache");
        let mut memo = Memo::default();
        memo.store(cache, "sum", None, Arc::from([1u8]));
        let previous = memo.items.back_mut().unwrap();
        previous.created -= TTL;
        let key = previous.name.as_ptr();
        memo.store(cache, "other", None, Arc::from([2u8]));
        memo.store(cache, "sum", None, Arc::from([3u8, 4, 5]));
        assert_eq!(memo.items.len(), 2);
        assert_eq!(memo.bytes, 4);
        assert_eq!(memo.items.back().unwrap().name.as_ptr(), key);
        let current = memo.lookup(cache, "sum", true).unwrap();
        assert_eq!(&*current.data, &[3, 4, 5]);
    }

    #[test]
    fn least_recently_used_and_expired_records_are_evicted() {
        let cache = Path::new("mycache");
        let mut memo = Memo::default();
        for i in 0..COUNT {
            memo.store(cache, &i.to_string(), None, Arc::from([0u8]));
        }
        assert!(memo.lookup(cache, "0", true).is_some());
        memo.store(cache, "another", None, Arc::from([1u8]));
        assert!(memo.lookup(cache, "1", true).is_none());
        assert!(memo.lookup(cache, "0", true).is_some());
        assert_eq!(memo.bytes, COUNT);
        memo.items.back_mut().unwrap().created -= TTL;
        assert!(memo.lookup(cache, "0", true).is_none());
        assert_eq!(memo.bytes, COUNT - 1);
    }
}

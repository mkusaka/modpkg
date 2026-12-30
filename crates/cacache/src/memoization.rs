//! npm/cacache lib/memoization.js. Callers opt in by passing an instance.
//! Keep memoized data local to the operation rather than sharing a process-
//! global cache across registries or installations.
use crate::entry_index;
use modpkg_ssri::Integrity;
use serde_json::Value;
use std::{
    collections::VecDeque,
    io::{Error, ErrorKind, Result},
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

    fn take(&mut self, cache: &Path, name: &str, digest: bool) -> Option<Item> {
        // npm memo keys contain the literal cache spelling, including trailing
        // separators and dot components that Path equality would discard.
        let pos = self.items.iter().position(|item| {
            item.cache.as_os_str() == cache.as_os_str()
                && item.name == name
                && item.entry.is_none() == digest
        })?;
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
        let item = self.take(cache, name, digest)?;
        if item.created.elapsed() >= TTL {
            return None;
        }
        self.push(item);
        self.items.back()
    }

    pub(crate) fn store(
        &mut self,
        cache: &Path,
        name: &str,
        entry: Option<Value>,
        data: Arc<[u8]>,
    ) {
        self.take(cache, name, entry.is_none());
        self.push(Item {
            cache: cache.to_owned(),
            name: name.to_owned(),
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
        Some(self.lookup(cache, &sri.to_string(), true)?.data.clone())
    }

    pub fn info(&mut self, cache: &Path, key: &str) -> Result<Option<Value>> {
        if let Some(item) = self.cached(cache, key) {
            return Ok(Some(item.entry));
        }
        entry_index::info(cache, key)
    }

    pub fn get(&mut self, cache: &Path, key: &str) -> Result<Record> {
        self.get_with_size(cache, key, None)
    }

    /// npm/cacache lib/get.js getData checks size only on a disk read.
    pub fn get_with_size(&mut self, cache: &Path, key: &str, size: Option<u64>) -> Result<Record> {
        if let Some(hit) = self.cached(cache, key) {
            return Ok(hit);
        }
        let entry = entry_index::info(cache, key)?
            .ok_or_else(|| Error::new(ErrorKind::NotFound, "ENOTCACHED"))?;
        let data: Arc<[u8]> = entry_index::read_entry_with_size(cache, &entry, size)?.into();
        self.remember(cache, &entry, data.clone());
        Ok(Record { entry, data })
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
        if let Some(hit) = self.cached_digest(cache, sri) {
            return Ok(hit);
        }
        let data: Arc<[u8]> = crate::read_with_size(cache, sri, size)?.into();
        self.store(cache, &sri.to_string(), None, data.clone());
        Ok(data)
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

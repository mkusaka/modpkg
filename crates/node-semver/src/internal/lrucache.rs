//! Port of npm/node-semver internal/lrucache.js. The access counter gives
//! BTreeMap the same oldest-first order as JavaScript's insertion-ordered Map.
use std::{
    collections::{BTreeMap, HashMap},
    hash::Hash,
};
const MAX: usize = 1000;
pub(crate) struct LruCache<K, V> {
    tick: u64,
    by_key: HashMap<K, (u64, V)>,
    by_age: BTreeMap<u64, K>,
}
impl<K: Eq + Hash + Clone, V> LruCache<K, V> {
    pub(crate) fn new() -> Self {
        Self {
            tick: 0,
            by_key: HashMap::new(),
            by_age: BTreeMap::new(),
        }
    }
    // A hit at the newest position cannot change eviction order. Check
    // that key by reference before constructing an owned lookup key.
    pub(crate) fn recent_key(&self) -> Option<&K> {
        self.by_age.last_key_value().map(|(_, key)| key)
    }
    pub(crate) fn recent_if(&self, matches: impl FnOnce(&K) -> bool) -> Option<&V> {
        let key = self.recent_key()?;
        if !matches(key) {
            return None;
        }
        self.by_key.get(key).map(|(_, value)| value)
    }
    pub(crate) fn get(&mut self, key: &K) -> Option<&V> {
        let (age, value) = self.by_key.get_mut(key)?;
        // Move the stored key on promotion. A newly allocated but equal
        // lookup string must not replace the Arc shared by both indexes.
        let stored = self.by_age.remove(age)?;
        self.tick += 1;
        *age = self.tick;
        self.by_age.insert(*age, stored);
        Some(value)
    }
    pub(crate) fn set(&mut self, key: K, value: Option<V>) {
        if let Some((old, _)) = self.by_key.remove(&key) {
            self.by_age.remove(&old);
        }
        if let Some(value) = value {
            if self.by_key.len() >= MAX
                && let Some((_, oldest)) = self.by_age.pop_first()
            {
                self.by_key.remove(&oldest);
            }
            self.tick += 1;
            self.by_age.insert(self.tick, key.clone());
            self.by_key.insert(key, (self.tick, value));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn newest_lookup_only_matches_the_last_live_entry() {
        let mut c = LruCache::new();
        for i in 0..MAX {
            c.set(i, Some(i));
        }
        assert_eq!(c.recent_if(|k| *k == 0), None);
        assert_eq!(c.get(&0), Some(&0));
        for _ in 0..MAX {
            assert_eq!(c.recent_if(|k| *k == 0), Some(&0));
        }
        c.set(MAX, Some(MAX));
        assert_eq!(c.get(&1), None);
        assert_eq!(c.recent_if(|k| *k == MAX), Some(&MAX));
        c.set(MAX, None);
        assert_eq!(c.recent_if(|k| *k == 0), Some(&0));
    }

    // npm/node-semver 10745038 internal/lrucache.js promotes on get.
    #[test]
    fn promoting_an_equal_key_keeps_the_original_allocation() {
        use std::sync::Arc;

        let mut cache = LruCache::new();
        let original: Arc<str> = Arc::from("^1.2.3");
        cache.set(original.clone(), Some(1));
        cache.set(Arc::from("^2.0.0"), Some(2));
        let lookup: Arc<str> = Arc::from("^1.2.3");
        assert_eq!(cache.get(&lookup), Some(&1));
        assert!(Arc::ptr_eq(cache.recent_key().unwrap(), &original));
        assert_eq!(Arc::strong_count(&lookup), 1);
        cache.set(lookup, None);
        assert_eq!(Arc::strong_count(&original), 1);
        assert_eq!(cache.recent_if(|k| k.as_ref() == "^2.0.0"), Some(&2));
    }

    #[test]
    fn basic_cache_operation() {
        let mut c = LruCache::new();
        for i in 0..1000 {
            c.set(i, Some(i));
        }
        for i in 0..1000 {
            assert_eq!(c.get(&i), Some(&i));
        }
        c.set(1001, Some(1001));
        assert_eq!(c.get(&0), None);
        c.set(42, None);
        assert_eq!(c.get(&42), None);
        c.set(42, Some(42));
        c.get(&1);
        c.set(1002, Some(1002));
        assert_eq!(c.get(&1), Some(&1));
        assert_eq!(c.get(&2), None);
    }
}

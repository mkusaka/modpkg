//! Serialize cold downloads by content address, never by URL alone.
//! A waiter reopens the verified cache entry. It cannot inherit another
//! caller's credentials, response headers or authorization error.
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, LazyLock, Mutex},
};

type Key = (PathBuf, String);
#[derive(Default)]
struct Flight {
    lock: Arc<Mutex<()>>,
    users: usize,
}
type Flights = HashMap<Key, Flight>;
static ACTIVE: LazyLock<Mutex<Flights>> = LazyLock::new(Mutex::default);

pub(crate) struct Download {
    key: Key,
    pub lock: Arc<Mutex<()>>,
}

impl Download {
    pub fn new(cache: &Path, sri: &str) -> Self {
        let key = (cache.to_owned(), sri.to_owned());
        let mut active = ACTIVE.lock().unwrap_or_else(|e| e.into_inner());
        let flight = active.entry(key.clone()).or_default();
        flight.users += 1;
        let lock = Arc::clone(&flight.lock);
        Self { key, lock }
    }
}

impl Drop for Download {
    fn drop(&mut self) {
        let mut active = ACTIVE.lock().unwrap_or_else(|e| e.into_inner());
        // Rust drops the Arc field after Drop::drop returns. Counting Arc
        // references here can leave the final two handles seeing each other
        // even though neither is still using the flight. Track active handles
        // under the table mutex so lookup and the last release are atomic.
        let flight = active.get_mut(&self.key).expect("registered flight");
        flight.users -= 1;
        if flight.users == 0 {
            active.remove(&self.key);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cached_tarball;
    use std::{
        io,
        sync::{
            Barrier,
            atomic::{AtomicUsize, Ordering},
        },
        thread,
        time::Duration,
    };

    #[test]
    fn concurrent_cold_misses_fetch_once_and_release_the_slot() {
        let tmp = tempfile::tempdir().unwrap();
        let data = b"shared archive";
        let sri = modpkg_ssri::from_data(data, "sha512").unwrap().to_string();
        let barrier = Barrier::new(12);
        let requests = AtomicUsize::new(0);
        thread::scope(|scope| {
            for _ in 0..12 {
                scope.spawn(|| {
                    barrier.wait();
                    let bytes = cached_tarball(&sri, tmp.path(), false, || {
                        requests.fetch_add(1, Ordering::Relaxed);
                        thread::sleep(Duration::from_millis(30));
                        Ok(data.to_vec())
                    })
                    .unwrap();
                    assert_eq!(bytes, data);
                });
            }
        });
        assert_eq!(requests.load(Ordering::Relaxed), 1);
        assert!(
            !ACTIVE
                .lock()
                .unwrap()
                .contains_key(&(tmp.path().to_owned(), sri))
        );
    }

    #[test]
    fn concurrent_releases_remove_the_entry_even_with_a_retained_lock() {
        let tmp = tempfile::tempdir().unwrap();
        let key = (tmp.path().to_owned(), String::from("concurrent-release"));
        let first = Download::new(&key.0, &key.1);
        // Simulate a handle whose field destructor has not run yet.
        let retained = Arc::clone(&first.lock);
        let second = Download::new(&key.0, &key.1);
        assert!(Arc::ptr_eq(&retained, &second.lock));
        drop(first);
        assert!(ACTIVE.lock().unwrap().contains_key(&key));
        drop(second);
        assert!(!ACTIVE.lock().unwrap().contains_key(&key));
        drop(retained);
    }

    #[test]
    fn failure_does_not_poison_retries_or_share_across_cache_roots() {
        let tmp = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        let data = b"retry";
        let sri = modpkg_ssri::from_data(data, "sha512").unwrap().to_string();
        let fetch = || Ok(data.to_vec());
        let denied = cached_tarball(&sri, tmp.path(), false, || {
            Err(io::ErrorKind::PermissionDenied.into())
        })
        .unwrap_err();
        assert_eq!(denied.kind(), io::ErrorKind::PermissionDenied);
        assert!(cached_tarball(&sri, tmp.path(), false, || Ok(vec![0])).is_err());
        assert_eq!(
            cached_tarball(&sri, tmp.path(), false, fetch).unwrap(),
            data
        );
        let err = cached_tarball(&sri, other.path(), true, || panic!("offline")).unwrap_err();
        assert_eq!(err.to_string(), "ENOTCACHED");
        assert_eq!(
            cached_tarball(&sri, other.path(), false, fetch).unwrap(),
            data
        );
    }
}

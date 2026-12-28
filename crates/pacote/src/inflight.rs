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
    // Serialize by the first preferred content address. Extra weaker pins
    // and SRI options do not change that address. Every waiter still checks
    // its complete pin independently before consuming any bytes.
    pub fn new(cache: &Path, integrity: &modpkg_ssri::Integrity) -> Self {
        let key = (cache.to_owned(), integrity.preferred().to_string());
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
        time::{Duration, Instant},
    };

    // The download owner holds its slot until every intended waiter is
    // registered. The deadline only guards against a broken lock protocol.
    fn wait_for_users(key: &Key, count: usize) {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let users = ACTIVE.lock().unwrap()[key].users;
            if users == count {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "expected {count} users, got {users}"
            );
            thread::yield_now();
        }
    }

    #[test]
    fn concurrent_cold_misses_fetch_once_and_release_the_slot() {
        let tmp = tempfile::tempdir().unwrap();
        let data = b"shared archive";
        let sri = modpkg_ssri::from_data(data, "sha512").unwrap().to_string();
        let key = (tmp.path().to_owned(), sri.clone());
        let barrier = Barrier::new(12);
        let requests = AtomicUsize::new(0);
        thread::scope(|scope| {
            for _ in 0..12 {
                scope.spawn(|| {
                    barrier.wait();
                    let bytes = cached_tarball(&sri, tmp.path(), false, || {
                        assert_eq!(requests.fetch_add(1, Ordering::Relaxed), 0);
                        wait_for_users(&key, 12);
                        Ok(data.to_vec())
                    })
                    .unwrap();
                    assert_eq!(bytes, data);
                });
            }
        });
        assert_eq!(requests.load(Ordering::Relaxed), 1);
        assert!(!ACTIVE.lock().unwrap().contains_key(&key));
    }

    #[test]
    fn a_waiter_retries_with_its_own_fetch_when_the_owner_fails() {
        let tmp = tempfile::tempdir().unwrap();
        let data = b"second caller";
        let sri = modpkg_ssri::from_data(data, "sha512").unwrap().to_string();
        let key = (tmp.path().to_owned(), sri.clone());
        let (started, ready) = std::sync::mpsc::channel();
        thread::scope(|scope| {
            let owner = scope.spawn(|| {
                cached_tarball(&sri, tmp.path(), false, || {
                    started.send(()).unwrap();
                    wait_for_users(&key, 2);
                    Err(io::ErrorKind::PermissionDenied.into())
                })
            });
            ready.recv_timeout(Duration::from_secs(10)).unwrap();
            let bytes = cached_tarball(&sri, tmp.path(), false, || Ok(data.to_vec())).unwrap();
            assert_eq!(bytes, data);
            let error = owner.join().unwrap().unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
        });
        assert!(!ACTIVE.lock().unwrap().contains_key(&key));
        let hit = cached_tarball(&sri, tmp.path(), true, || panic!("offline")).unwrap();
        assert_eq!(hit, data);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn verified_waiters_use_their_own_registry_after_a_denied_download() {
        use crate::remote::verified_registry;
        use modpkg_config::Config;
        use std::{
            io::{BufRead, BufReader, Write},
            process::{Command, Stdio},
        };

        let mut server = Command::new("python3")
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .args(["../../tools/identity-mtls.py", "inflight"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut lines = BufReader::new(server.stdout.take().unwrap()).lines();
        let root = PathBuf::from(lines.next().unwrap().unwrap());
        let addr = lines.next().unwrap().unwrap();
        assert!(addr.starts_with("127.0.0.1:"));
        let config = |scope: &str| {
            let file = root.join(format!("{scope}.npmrc"));
            std::fs::write(
                &file,
                format!(
                    "registry=https://{addr}/{scope}/\n//{addr}/{scope}/:_authToken=fixture-{scope}\n\
                     fetch-retries=0\nfetch-timeout=10000\nallow-remote=none\n"
                ),
            )
            .unwrap();
            let options = [
                ("userconfig".into(), file.display().to_string()),
                ("cafile".into(), root.join("ca.pem").display().to_string()),
                ("cache".into(), root.join("cache").display().to_string()),
            ];
            Config::load_from(&root, &Default::default(), &options.into(), None).unwrap()
        };
        let owner = config("owner");
        let waiter = config("waiter");
        let bytes = include_bytes!("../tests/fixtures/abbrev-1.1.1.tgz");
        let strong = modpkg_ssri::from_data(bytes, "sha512").unwrap().to_string();
        let weak = modpkg_ssri::from_data(bytes, "sha256").unwrap();
        let mixed = format!("{weak} {strong}");
        let key = (owner.cache(), strong.clone());
        assert_eq!(owner.cache(), waiter.cache());
        let request = |config: &Config, sri: &str| {
            let base = config.get("registry").unwrap();
            verified_registry(config, base, &format!("{base}pkg.tgz"), sri)
        };
        let start = Instant::now();
        thread::scope(|scope| {
            let first = scope.spawn(|| request(&owner, &strong));
            assert_eq!(lines.next().unwrap().unwrap(), "pending");
            let queued = [&mixed, &strong, &mixed].map(|sri| {
                let waiter = &waiter;
                scope.spawn(move || request(waiter, sri))
            });
            wait_for_users(&key, 4);
            writeln!(server.stdin.as_mut().unwrap(), "release").unwrap();
            let error = first.join().unwrap().err().unwrap();
            let http = error
                .get_ref()
                .unwrap()
                .downcast_ref::<modpkg_npm_registry_fetch::errors::HttpError>()
                .unwrap();
            assert_eq!(http.status.as_u16(), 401);
            for handle in queued {
                assert_eq!(handle.join().unwrap().unwrap().into_bytes().unwrap(), bytes);
            }
        });
        let cold = start.elapsed().as_nanos();
        assert!(!ACTIVE.lock().unwrap().contains_key(&key));
        writeln!(server.stdin.as_mut().unwrap(), "warm").unwrap();
        let start = Instant::now();
        assert_eq!(
            request(&waiter, &mixed).unwrap().into_bytes().unwrap(),
            bytes
        );
        let warm = start.elapsed().as_nanos();
        let denied = verified_registry(
            &waiter,
            waiter.get("registry").unwrap(),
            &format!("https://{addr}/owner/pkg.tgz"),
            &strong,
        );
        assert_eq!(
            denied.err().unwrap().kind(),
            io::ErrorKind::PermissionDenied
        );
        writeln!(server.stdin.as_mut().unwrap(), "done").unwrap();
        assert!(server.wait().unwrap().success());
        let counts = lines.next().unwrap().unwrap();
        assert_eq!(counts, "cold_gets=2 warm_gets=0");
        println!(
            "verified_registry callers=4 denied=1 accepted=3 {counts} cold_ns={cold} warm_ns={warm}"
        );
    }

    #[test]
    fn mixed_algorithms_share_only_the_strongest_address() {
        use modpkg_ssri::{Integrity, from_data};
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let weak = from_data(b"archive", "sha256").unwrap();
        let strong = from_data(b"archive", "sha512").unwrap();
        let other = from_data(b"other", "sha512").unwrap();
        let slot = |s: &str| Download::new(root, &Integrity::parse(s).unwrap());
        let first = slot(&strong.to_string());
        for alias in [
            format!("{weak} {strong}"),
            format!("{strong}?metadata {weak}"),
            format!("  {strong}   "),
        ] {
            assert!(Arc::ptr_eq(&first.lock, &slot(&alias).lock));
        }
        assert!(!Arc::ptr_eq(&first.lock, &slot(&weak.to_string()).lock));
        assert!(!Arc::ptr_eq(
            &first.lock,
            &slot(&format!("{weak} {other}")).lock
        ));
        // A successful transfer under an alternate digest must not authorize
        // a waiter pinned only to the first, unavailable digest.
        let mixed = format!("{strong} {other}");
        assert_eq!(
            cached_tarball(&mixed, root, false, || Ok(b"other".to_vec())).unwrap(),
            b"other"
        );
        assert!(cached_tarball(&strong.to_string(), root, true, || panic!()).is_err());
        assert_eq!(
            cached_tarball(&strong.to_string(), root, false, || Ok(b"archive".to_vec())).unwrap(),
            b"archive"
        );
    }

    #[test]
    fn concurrent_releases_remove_the_entry_even_with_a_retained_lock() {
        let tmp = tempfile::tempdir().unwrap();
        let sri = modpkg_ssri::from_data(b"concurrent-release", "sha512")
            .unwrap()
            .to_string();
        let pin = modpkg_ssri::Integrity::parse(&sri).unwrap();
        let key = (tmp.path().to_owned(), sri);
        let first = Download::new(&key.0, &pin);
        // Simulate a handle whose field destructor has not run yet.
        let retained = Arc::clone(&first.lock);
        let second = Download::new(&key.0, &pin);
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

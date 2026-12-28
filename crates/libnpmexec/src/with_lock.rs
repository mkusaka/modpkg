//! Directory leases compatible with npm/cli workspaces/libnpmexec/lib/with-lock.js.
//! Keep the lock directory empty so npm can reclaim an abandoned lease.
use std::{
    fs::{self, File, Metadata},
    io::{self, Error, ErrorKind},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const STALE: Duration = Duration::from_secs(60);
const HEARTBEAT: Duration = Duration::from_secs(1);

fn compromised() -> Error {
    Error::other("ECOMPROMISED: Lock compromised")
}
fn busy(e: &Error) -> bool {
    e.kind() == ErrorKind::ResourceBusy || cfg!(windows) && e.kind() == ErrorKind::PermissionDenied
}
fn rounded(time: SystemTime) -> u64 {
    (time.duration_since(UNIX_EPOCH).unwrap_or_default() + Duration::from_millis(500)).as_secs()
}

#[cfg(unix)]
fn same_dir(a: &Metadata, b: &Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    (a.dev(), a.ino()) == (b.dev(), b.ino())
}
#[cfg(not(unix))]
fn same_dir(a: &Metadata, b: &Metadata) -> bool {
    a.created()
        .is_ok_and(|t| b.created().is_ok_and(|other| other == t))
}

fn directory(path: &Path) -> io::Result<File> {
    let mut options = fs::OpenOptions::new();
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // FILE_{READ,WRITE}_ATTRIBUTES and FILE_FLAG_BACKUP_SEMANTICS open a
        // directory for timestamp maintenance without requesting file writes.
        options.access_mode(0x80 | 0x100).custom_flags(0x02000000);
    }
    options.read(true).open(path)
}

trait Filesystem: Sync {
    fn mkdir(&self, p: &Path) -> io::Result<()> {
        fs::create_dir(p)
    }
    fn stat(&self, p: &Path) -> io::Result<Metadata> {
        fs::symlink_metadata(p)
    }
    fn touch(&self, file: &File, mtime: SystemTime) -> io::Result<()> {
        file.set_modified(mtime)
    }
    fn remove(&self, p: &Path) -> io::Result<()> {
        fs::remove_dir(p)
    }
}
struct Native;
impl Filesystem for Native {}

fn contended_stat(fs: &impl Filesystem, path: &Path) -> io::Result<Metadata> {
    // Recheck the same path before attempting any new directory creation.
    for _ in 0..3 {
        match fs.stat(path) {
            Err(e) if cfg!(windows) && e.kind() == ErrorKind::PermissionDenied => {
                thread::sleep(Duration::from_millis(10));
            }
            result => return result,
        }
    }
    fs.stat(path)
}

fn acquire(fs: &impl Filesystem, path: &Path) -> io::Result<File> {
    let mut delay = Duration::from_millis(100);
    let mut denied = 0;
    loop {
        let conflict = match fs.mkdir(path) {
            Ok(()) => {
                let file = directory(path).map_err(|_| compromised())?;
                let stat = fs.stat(path).map_err(|_| compromised())?;
                if !stat.is_dir() || !same_dir(&file.metadata()?, &stat) {
                    return Err(compromised());
                }
                return Ok(file);
            }
            Err(e) if e.kind() == ErrorKind::AlreadyExists || busy(&e) => e,
            Err(e) => return Err(e),
        };
        let stat = match contended_stat(fs, path) {
            Ok(m) => m,
            Err(e)
                if e.kind() == ErrorKind::NotFound
                    && conflict.kind() == ErrorKind::PermissionDenied =>
            {
                // Windows can reject creation while the old directory is
                // delete-pending, even after its name has disappeared.
                if denied == 3 {
                    return Err(conflict);
                }
                denied += 1;
                thread::sleep(Duration::from_millis(10 * denied));
                continue;
            }
            Err(e) if e.kind() == ErrorKind::NotFound => continue,
            Err(e) => return Err(e),
        };
        if !stat.is_dir() {
            return Err(Error::new(
                ErrorKind::NotADirectory,
                "expected an npm lock directory",
            ));
        }
        if stat.modified()?.elapsed().is_ok_and(|age| age > STALE) {
            // Serialize only the final stale check and removal. Otherwise two
            // local contenders can both validate the same stale directory,
            // and the later removal can target the winner's new lease.
            static TAKEOVER: Mutex<()> = Mutex::new(());
            let _takeover = TAKEOVER.lock().map_err(|_| compromised())?;
            // Recheck identity and timestamp before attempting a stale takeover.
            match contended_stat(fs, path) {
                Ok(now) if same_dir(&stat, &now) && stat.modified()? == now.modified()? => {}
                Ok(_) => continue,
                Err(e) if e.kind() == ErrorKind::NotFound => continue,
                Err(e) => return Err(e),
            }
            match fs.remove(path) {
                Ok(()) => continue,
                Err(e) if e.kind() == ErrorKind::NotFound => continue,
                Err(e) if busy(&e) => {}
                Err(e) => return Err(e),
            }
        }
        thread::sleep(delay);
        delay = (delay * 2).min(Duration::from_secs(5));
    }
}

// Keep the original directory handle alive until both the heartbeat and
// ordinary release finish. Weak entries cannot prolong ownership.
static ACTIVE: Mutex<Vec<Weak<Mutex<LeaseState>>>> = Mutex::new(Vec::new());

struct LeaseState {
    path: PathBuf,
    file: File,
    mtime: u64,
    released: bool,
}

impl LeaseState {
    fn verify(&self, fs: &impl Filesystem) -> io::Result<()> {
        let observed = fs.stat(&self.path).map_err(|_| compromised())?;
        if !observed.is_dir()
            || !same_dir(&self.file.metadata()?, &observed)
            || rounded(observed.modified()?) != self.mtime
        {
            return Err(compromised());
        }
        Ok(())
    }

    fn release(&mut self, fs: &impl Filesystem) -> io::Result<()> {
        if self.released {
            return Ok(());
        }
        self.released = true;
        // Windows can deny removal transiently while another process
        // examines the lease. Never retry a delete by path alone.
        for retry in 0..3 {
            self.verify(fs)?;
            match fs.remove(&self.path) {
                Err(e) if busy(&e) => thread::sleep(Duration::from_millis(10 << retry)),
                result => return result,
            }
        }
        self.verify(fs)?;
        fs.remove(&self.path)
    }
}

struct Lease<'a, F: Filesystem> {
    fs: &'a F,
    state: Arc<Mutex<LeaseState>>,
}

impl<F: Filesystem> Lease<'_, F> {
    fn touch(&self, stop: &mpsc::Receiver<()>) -> io::Result<()> {
        let mut state = self.state.lock().map_err(|_| compromised())?;
        if state.released {
            return Err(compromised());
        }
        state.verify(self.fs)?;
        if matches!(stop.try_recv(), Err(mpsc::TryRecvError::Disconnected)) {
            return Ok(());
        }
        state.mtime = rounded(SystemTime::now());
        let time = UNIX_EPOCH + Duration::from_secs(state.mtime);
        self.fs.touch(&state.file, time)
    }

    fn release(&self) -> io::Result<()> {
        let mut state = self.state.lock().map_err(|_| compromised())?;
        state.release(self.fs)
    }
}

impl<F: Filesystem> Drop for Lease<'_, F> {
    fn drop(&mut self) {
        if let Ok(mut active) = ACTIVE.lock() {
            let ours = Arc::downgrade(&self.state);
            active.retain(|other| !other.ptr_eq(&ours));
        }
        let _ = self.release();
    }
}

/// Synchronously close outstanding npm exec leases at process shutdown.
/// Call only after dispatch has ended, immediately before returning from
/// main or calling process::exit. This is not a signal handler.
pub fn release_locks_on_exit() {
    let outstanding = {
        let mut active = ACTIVE.lock().unwrap_or_else(|err| err.into_inner());
        std::mem::take(&mut *active)
    };
    for entry in outstanding {
        if let Some(lease) = entry.upgrade()
            && let Ok(mut state) = lease.lock()
        {
            let _ = state.release(&Native);
        }
    }
}

/// Serialize access across processes. Long-running callbacks should check
/// the flag between operations and stop as soon as ownership is lost.
pub fn with_lock<T>(path: &Path, cb: impl FnOnce(&AtomicBool) -> io::Result<T>) -> io::Result<T> {
    let path = std::path::absolute(path)?;
    run(&Native, &path, HEARTBEAT, cb)
}

fn run<T>(
    fs: &impl Filesystem,
    path: &Path,
    interval: Duration,
    cb: impl FnOnce(&AtomicBool) -> io::Result<T>,
) -> io::Result<T> {
    let file = acquire(fs, path)?;
    let mtime = rounded(file.metadata()?.modified()?);
    let state = Arc::new(Mutex::new(LeaseState {
        path: path.to_owned(),
        file,
        mtime,
        released: false,
    }));
    let lease = Lease { fs, state };
    ACTIVE
        .lock()
        .map_err(|_| compromised())?
        .push(Arc::downgrade(&lease.state));
    let lost = AtomicBool::new(false);
    let result = thread::scope(|scope| {
        let (stop, wait) = mpsc::channel::<()>();
        let guard = &lease;
        let flag = &lost;
        let worker = thread::Builder::new().spawn_scoped(scope, move || {
            while let Err(mpsc::RecvTimeoutError::Timeout) = wait.recv_timeout(interval) {
                if guard.touch(&wait).is_err() {
                    flag.store(true, Ordering::Release);
                    break;
                }
            }
        })?;
        let result = cb(&lost);
        drop(stop);
        worker.join().map_err(|_| compromised())?;
        result
    });
    if lost.load(Ordering::Acquire) {
        lease.state.lock().map_err(|_| compromised())?.released = true;
        return Err(compromised());
    }
    lease.release()?;
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Mutex, atomic::AtomicUsize};
    const FAST: Duration = Duration::from_millis(10);

    #[test]
    fn concurrent_locking() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("a.lock");
        let events = Mutex::new(Vec::new());
        thread::scope(|s| {
            let (tx, rx) = mpsc::channel();
            let (p, events_ref) = (&path, &events);
            let first = s.spawn(move || {
                with_lock(p, |_| {
                    events_ref.lock().unwrap().push("lock1 acquired");
                    tx.send(()).unwrap();
                    thread::sleep(Duration::from_millis(100));
                    events_ref.lock().unwrap().push("lock1 released");
                    Ok("lock1")
                })
            });
            rx.recv_timeout(Duration::from_secs(3)).unwrap();
            let second = with_lock(&path, |_| {
                events.lock().unwrap().push("lock2 acquired");
                events.lock().unwrap().push("lock2 released");
                Ok("lock2")
            })
            .unwrap();
            assert_eq!(second, "lock2");
            assert_eq!(first.join().unwrap().unwrap(), "lock1");
        });
        assert_eq!(
            *events.lock().unwrap(),
            [
                "lock1 acquired",
                "lock1 released",
                "lock2 acquired",
                "lock2 released"
            ]
        );
        assert!(!path.exists());
    }

    #[test]
    fn independent_locks() {
        let root = tempfile::tempdir().unwrap();
        let result = with_lock(&root.path().join("a.lock"), |_| {
            assert_eq!(
                with_lock(&root.path().join("b.lock"), |_| Ok("lock2"))?,
                "lock2"
            );
            Ok("lock1")
        });
        assert_eq!(result.unwrap(), "lock1");
    }
    #[test]
    fn callback_results() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("a.lock");
        assert_eq!(
            with_lock::<()>(&path, |_| Err(Error::other("test error")))
                .unwrap_err()
                .to_string(),
            "test error"
        );
        assert_eq!(
            with_lock(&path, |_| Ok("test value")).unwrap(),
            "test value"
        );
        assert_eq!(
            with_lock(&root.path().join("missing/child.lock"), |_| Ok(()))
                .unwrap_err()
                .kind(),
            ErrorKind::NotFound
        );
        assert!(!path.exists());
    }
    fn stale(p: &Path) {
        fs::create_dir(p).unwrap();
        directory(p)
            .unwrap()
            .set_modified(SystemTime::now() - Duration::from_secs(120))
            .unwrap();
    }
    #[test]
    fn takeover_race() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("a.lock");
        stale(&path);
        thread::scope(|s| {
            let workers: Vec<_> = (0..3)
                .map(|i| {
                    let p = &path;
                    s.spawn(move || with_lock(p, |_| Ok(i)))
                })
                .collect();
            let mut acquired = 0;
            for (i, w) in workers.into_iter().enumerate() {
                match w.join().unwrap() {
                    Ok(n) => {
                        assert_eq!(i, n);
                        acquired += 1
                    }
                    Err(e) => assert!(e.to_string().starts_with("ECOMPROMISED"), "{e}"),
                }
            }
            assert!(acquired > 0);
        });
    }

    #[derive(Default)]
    struct Faults {
        mkdir: Option<ErrorKind>,
        stat: Option<ErrorKind>,
        remove: Option<ErrorKind>,
        attempts: AtomicUsize,
        removals: AtomicUsize,
    }
    impl Filesystem for Faults {
        fn mkdir(&self, path: &Path) -> io::Result<()> {
            if self.attempts.fetch_add(1, Ordering::Relaxed) == 0
                && let Some(kind) = self.mkdir
            {
                return Err(kind.into());
            }
            fs::create_dir(path)
        }
        fn stat(&self, path: &Path) -> io::Result<Metadata> {
            if let Some(kind) = self.stat {
                return Err(kind.into());
            }
            fs::symlink_metadata(path)
        }
        fn remove(&self, path: &Path) -> io::Result<()> {
            if self.removals.fetch_add(1, Ordering::Relaxed) == 0
                && let Some(kind) = self.remove
            {
                return Err(kind.into());
            }
            fs::remove_dir(path)
        }
    }
    #[test]
    fn retry_acquisition() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("a.lock");
        for mkdir in [ErrorKind::ResourceBusy, ErrorKind::AlreadyExists] {
            let fs = Faults {
                mkdir: Some(mkdir),
                ..Default::default()
            };
            assert!(run(&fs, &path, FAST, |_| Ok(true)).unwrap());
            assert_eq!(fs.attempts.load(Ordering::Relaxed), 2);
        }
        for remove in [None, Some(ErrorKind::ResourceBusy)] {
            stale(&path);
            let fs = Faults {
                remove,
                ..Default::default()
            };
            assert_eq!(
                run(&fs, &path, FAST, |_| Ok("test value")).unwrap(),
                "test value"
            );
            assert_eq!(
                fs.attempts.load(Ordering::Relaxed),
                if remove.is_some() { 3 } else { 2 }
            );
        }
    }
    #[cfg(windows)]
    #[test]
    fn retry_delete_pending_directory() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("a.lock");
        let fs = Faults {
            mkdir: Some(ErrorKind::PermissionDenied),
            ..Default::default()
        };
        run(&fs, &path, FAST, |_| Ok(())).unwrap();
        assert_eq!(fs.attempts.load(Ordering::Relaxed), 2);
        assert!(!path.exists());
    }

    #[test]
    fn release_rechecks_ownership_after_contention() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("a.lock");
        let fs = Faults {
            remove: Some(ErrorKind::ResourceBusy),
            ..Default::default()
        };
        run(&fs, &path, FAST, |_| Ok(())).unwrap();
        assert_eq!(fs.removals.load(Ordering::Relaxed), 2);
        assert!(!path.exists());

        struct Replaced;
        impl Filesystem for Replaced {
            fn remove(&self, p: &Path) -> io::Result<()> {
                fs::rename(p, p.with_extension("old"))?;
                stale(p);
                Err(ErrorKind::ResourceBusy.into())
            }
        }
        let error = run(&Replaced, &path, FAST, |_| Ok(())).unwrap_err();
        assert!(error.to_string().starts_with("ECOMPROMISED"));
        assert!(path.is_dir());
    }

    #[test]
    fn persistent_busy_release_is_bounded() {
        #[derive(Default)]
        struct Busy(AtomicUsize);
        impl Filesystem for Busy {
            fn remove(&self, _: &Path) -> io::Result<()> {
                self.0.fetch_add(1, Ordering::Relaxed);
                Err(ErrorKind::ResourceBusy.into())
            }
        }
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("a.lock");
        let fs = Busy::default();
        let error = run(&fs, &path, FAST, |_| Ok(())).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::ResourceBusy);
        assert_eq!(fs.0.load(Ordering::Relaxed), 4);
        assert!(path.is_dir());
    }

    #[cfg(windows)]
    #[test]
    fn release_retries_transient_access_denied() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("a.lock");
        let fs = Faults {
            remove: Some(ErrorKind::PermissionDenied),
            ..Default::default()
        };
        run(&fs, &path, FAST, |_| Ok(())).unwrap();
        assert_eq!(fs.removals.load(Ordering::Relaxed), 2);
        assert!(!path.exists());
    }

    #[test]
    fn unwind_releases_outstanding_lease() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("a.lock");
        let panic = std::panic::catch_unwind(|| {
            with_lock(&path, |_| -> io::Result<()> {
                assert!(path.is_dir());
                panic!("stop callback");
            })
        })
        .unwrap_err();
        assert_eq!(panic.downcast_ref::<&str>(), Some(&"stop callback"));
        let missing = path.symlink_metadata().unwrap_err();
        assert_eq!(missing.kind(), ErrorKind::NotFound);
        with_lock(&path, |_| Ok(())).unwrap();
    }

    #[test]
    fn propagate_io_errors() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("a.lock");
        for old in [false, true] {
            if old {
                stale(&path)
            }
            let fs = Faults {
                remove: Some(ErrorKind::NotADirectory),
                ..Default::default()
            };
            assert_eq!(
                run(&fs, &path, FAST, |_| {
                    assert!(!old);
                    Ok(())
                })
                .unwrap_err()
                .kind(),
                ErrorKind::NotADirectory
            );
            fs::remove_dir(&path).unwrap();
        }
        let fs = Faults {
            mkdir: Some(ErrorKind::AlreadyExists),
            stat: Some(ErrorKind::PermissionDenied),
            ..Default::default()
        };
        assert_eq!(
            run(&fs, &path, FAST, |_| -> io::Result<()> { panic!() })
                .unwrap_err()
                .kind(),
            ErrorKind::PermissionDenied
        );
    }
    #[test]
    fn compromised_lock() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("a.lock");
        for replace in [false, true] {
            let err = run(&Native, &path, FAST, |flag| {
                // Move the open directory aside so Windows can create another
                // directory at the same path while the original handle lives.
                fs::rename(
                    &path,
                    root.path().join(if replace { "second" } else { "first" }),
                )?;
                if replace {
                    stale(&path)
                }
                let deadline = std::time::Instant::now() + Duration::from_secs(3);
                while !flag.load(Ordering::Acquire) && std::time::Instant::now() < deadline {
                    thread::sleep(FAST)
                }
                assert!(flag.load(Ordering::Acquire));
                Ok(())
            })
            .unwrap_err();
            assert!(err.to_string().starts_with("ECOMPROMISED"));
            assert_eq!(path.exists(), replace);
        }
    }
    #[test]
    fn timestamp_rounding() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("a.lock");
        run(&Native, &path, FAST, |_| {
            let dir = directory(&path)?;
            let ts = rounded(dir.metadata()?.modified()?);
            dir.set_modified(UNIX_EPOCH + Duration::from_secs(ts) - Duration::from_micros(1))?;
            thread::sleep(FAST * 4);
            Ok(())
        })
        .unwrap();
        assert!(!path.exists());
    }

    #[test]
    fn maintenance_race() {
        struct Slow {
            stat_count: AtomicUsize,
            touch_count: AtomicUsize,
            start: mpsc::Sender<()>,
        }
        impl Filesystem for Slow {
            fn stat(&self, p: &Path) -> io::Result<Metadata> {
                let stat = fs::symlink_metadata(p)?;
                if self.stat_count.fetch_add(1, Ordering::Relaxed) == 1 {
                    self.start.send(()).unwrap();
                    thread::sleep(FAST * 5);
                }
                Ok(stat)
            }
            fn touch(&self, file: &File, mtime: SystemTime) -> io::Result<()> {
                self.touch_count.fetch_add(1, Ordering::Release);
                file.set_modified(mtime)
            }
        }
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("a.lock");
        for release in [true, false] {
            let (start, rx) = mpsc::channel();
            let fs = Slow {
                stat_count: AtomicUsize::new(0),
                touch_count: AtomicUsize::new(0),
                start,
            };
            let result = run(&fs, &path, FAST, |flag| {
                rx.recv_timeout(Duration::from_secs(3)).unwrap();
                if !release {
                    let deadline = std::time::Instant::now() + Duration::from_secs(3);
                    while fs.touch_count.load(Ordering::Acquire) == 0
                        && std::time::Instant::now() < deadline
                    {
                        thread::sleep(FAST)
                    }
                }
                assert!(!flag.load(Ordering::Acquire));
                Ok("test value")
            })
            .unwrap();
            assert_eq!(result, "test value");
            assert_eq!(fs.touch_count.load(Ordering::Acquire) == 0, release);
            assert!(!path.exists());
        }
    }
}

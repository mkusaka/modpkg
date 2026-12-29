//! Bounded-memory integrity checks. Readers see only private snapshots, never
//! a shared cache file that can change between verification and extraction.
use crate::{content::read::with_content_sri, content_path};
use modpkg_ssri::{Hash, Integrity, IntegrityStream};
use std::{
    fs::File,
    io::{self, Cursor, Error, ErrorKind, Read, Seek},
    path::Path,
    sync::atomic::{AtomicUsize, Ordering::Relaxed},
};
use tempfile::SpooledData;

/// Keep the same cutoff used by pacote's repeated-extraction cache.
const MEMORY_LIMIT: usize = 4 * 1024 * 1024;

// Windows cannot use the Linux clone path. Bound extra private cache
// snapshots across all workers, falling back to disk without waiting.
const ARCHIVE_BUDGET: usize = 16 * 1024 * 1024;
static AVAILABLE: AtomicUsize = AtomicUsize::new(ARCHIVE_BUDGET);

struct Reservation(usize);

impl Reservation {
    fn acquire(size: u64) -> Option<Self> {
        let bytes = usize::try_from(size).ok()?;
        let mut free = AVAILABLE.load(Relaxed);
        loop {
            let remaining = free.checked_sub(bytes)?;
            match AVAILABLE.compare_exchange_weak(free, remaining, Relaxed, Relaxed) {
                Ok(_) => return Some(Self(bytes)),
                Err(current) => free = current,
            }
        }
    }
}

impl Drop for Reservation {
    fn drop(&mut self) {
        AVAILABLE.fetch_add(self.0, Relaxed);
    }
}

pub struct VerifiedContent {
    storage: SpooledData,
    reservation: Option<Reservation>,
    #[cfg(test)]
    cache_reflink: Option<bool>,
    hash: Hash,
    size: u64,
}

impl VerifiedContent {
    /// No bytes are exposed until EOF, size and integrity all agree.
    pub fn from_reader(reader: impl Read, pin: &Integrity, size: Option<u64>) -> io::Result<Self> {
        let mut stream = IntegrityStream::new(&[&pin.preferred().algorithm])?;
        let storage = if let Some(len) = size.filter(|&n| n <= MEMORY_LIMIT as u64) {
            // Never grow an allocation from an untrusted length. Read through
            // EOF so late errors and the exact EBADSIZE count are preserved.
            let mut bytes = Vec::with_capacity(len as usize);
            let mut reader = reader;
            stream.copy_to(reader.by_ref().take(len), &mut bytes)?;
            if bytes.len() == len as usize {
                stream.copy_to(reader, io::sink())?;
            }
            SpooledData::InMemory(Cursor::new(bytes))
        } else {
            let mut spool =
                tempfile::spooled_tempfile(if size.is_some() { 0 } else { MEMORY_LIMIT });
            stream.copy_to(reader, &mut spool)?;
            spool.into_inner()
        };
        let verified = stream.finish(Some(pin), size)?;
        let mut content = Self {
            storage,
            reservation: None,
            #[cfg(test)]
            cache_reflink: None,
            hash: verified.verified.expect("checked integrity"),
            size: verified.size,
        };
        content.rewind()?;
        Ok(content)
    }

    pub fn size(&self) -> u64 {
        self.size
    }
    pub fn digest(&self) -> &Hash {
        &self.hash
    }
    /// Restart a whole-content operation after a caller inspected the
    /// stream. This only seeks within the private verified snapshot.
    pub fn rewind(&mut self) -> io::Result<()> {
        match &mut self.storage {
            SpooledData::InMemory(cursor) => cursor.rewind(),
            SpooledData::OnDisk(file) => file.rewind(),
        }
    }

    pub fn as_slice(&self) -> Option<&[u8]> {
        // Large snapshots still take the streaming extraction path. Do not
        // let callers seed an additional extracted cache from these bytes.
        if self.reservation.is_some() {
            return None;
        }
        match &self.storage {
            SpooledData::InMemory(cursor) => Some(cursor.get_ref()),
            SpooledData::OnDisk(_) => None,
        }
    }
    /// A URL index and a package manifest may use different algorithms.
    /// Check both against the same private snapshot.
    pub fn check_pin(&mut self, pin: &Integrity) -> io::Result<()> {
        if pin.candidates().any(|hash| hash == &self.hash) {
            return Ok(());
        }
        match &mut self.storage {
            SpooledData::InMemory(data) => pin.check_data(data.get_ref()).map(|_| ()),
            SpooledData::OnDisk(file) => {
                file.rewind()?;
                let checked = pin.check_stream(&mut *file, Some(self.size));
                file.rewind()?;
                checked.map(|_| ())
            }
        }
    }

    /// Compatibility for callers whose return type explicitly requires owned bytes.
    pub fn into_bytes(self) -> io::Result<Vec<u8>> {
        match self.storage {
            SpooledData::InMemory(cursor) => Ok(cursor.into_inner()),
            SpooledData::OnDisk(mut file) => {
                file.rewind()?;
                let size = usize::try_from(self.size)
                    .map_err(|_| Error::other("archive exceeds address space"))?;
                let mut bytes = vec![0; size];
                file.read_exact(&mut bytes)?;
                Ok(bytes)
            }
        }
    }

    /// Publish only a complete verified snapshot. Keep the staging handle
    /// private for extraction even after publishing the cache entry.
    pub fn publish(&mut self, cache: &Path) -> io::Result<()> {
        if let SpooledData::InMemory(cursor) = &self.storage {
            return crate::publish(cache, &self.hash, cursor.get_ref());
        }
        self.publish_disk(cache, |dir| tempfile::NamedTempFile::new_in(dir))
    }

    fn publish_disk(
        &mut self,
        cache: &Path,
        stage: impl FnOnce(&Path) -> io::Result<tempfile::NamedTempFile>,
    ) -> io::Result<()> {
        let SpooledData::OnDisk(file) = &mut self.storage else {
            unreachable!()
        };
        let path = content_path(cache, &self.hash);
        crate::util::mkdir(cache)?;
        crate::util::check_parent(cache, &path, true)?;
        file.rewind()?;
        // Avoid copying a second large archive into staging on a repeated
        // put. Verify this exact address, then keep reading our private copy.
        if path
            .symlink_metadata()
            .is_ok_and(|m| m.is_file() && m.len() == self.size)
            && let Ok(existing) = File::open(&path)
        {
            let pin = Integrity::parse(&self.hash.to_string())?;
            if pin.check_stream(existing, Some(self.size)).is_ok() {
                return Ok(());
            }
        }
        let mut staged = stage(path.parent().unwrap())?;
        let count = io::copy(file, staged.as_file_mut())?;
        file.rewind()?;
        if count != self.size {
            return Err(Error::new(
                ErrorKind::UnexpectedEof,
                "EBADSIZE: incomplete cache write",
            ));
        }
        match staged.into_temp_path().persist_noclobber(&path) {
            Ok(()) => Ok(()),
            Err(e) if crate::publication_conflict(&e.error, &path) => {
                let existing = File::open(&path)?;
                let pin = Integrity::parse(&self.hash.to_string())?;
                match pin.check_stream(existing, Some(self.size)) {
                    Ok(_) => Ok(()),
                    Err(err) if err.kind() == ErrorKind::InvalidData => {
                        e.path.persist(&path).map_err(|e| e.error)
                    }
                    Err(err) => Err(err),
                }
            }
            Err(e) => Err(e.error),
        }
    }
}
impl Read for VerifiedContent {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match &mut self.storage {
            SpooledData::InMemory(data) => data.read(buf),
            SpooledData::OnDisk(file) => file.read(buf),
        }
    }
}

fn clone_snapshot(_source: &File, _dest: &File) -> bool {
    #[cfg(all(
        target_os = "linux",
        not(any(target_arch = "sparc", target_arch = "sparc64"))
    ))]
    {
        rustix::fs::ioctl_ficlone(_dest, _source).is_ok()
    }
    #[cfg(not(all(
        target_os = "linux",
        not(any(target_arch = "sparc", target_arch = "sparc64"))
    )))]
    false
}

// This is only the disk-to-disk fallback for cache entries above 4 MiB.
// Amortize file operations without increasing any network reader's buffer.
fn copy_snapshot(
    stream: &mut IntegrityStream,
    input: impl Read,
    output: impl io::Write,
) -> io::Result<()> {
    if cfg!(any(target_os = "linux", target_os = "macos", windows)) {
        stream.copy_large_to(input, output)
    } else {
        stream.copy_to(input, output)
    }
}

pub fn read_verified(cache: &Path, pin: &Integrity) -> io::Result<VerifiedContent> {
    read_snapshot(cache, pin, false)
}

/// Use bounded extra memory for Windows archive cache hits only.
pub fn read_verified_archive(cache: &Path, pin: &Integrity) -> io::Result<VerifiedContent> {
    read_snapshot(cache, pin, cfg!(windows))
}

fn read_snapshot(cache: &Path, pin: &Integrity, reserve: bool) -> io::Result<VerifiedContent> {
    with_content_sri(pin, |hash| {
        let mut file = File::open(content_path(cache, hash))?;
        let size = file.metadata()?.len();
        let reservation = if reserve && size > MEMORY_LIMIT as u64 {
            Reservation::acquire(size)
        } else {
            None
        };
        if size <= MEMORY_LIMIT as u64 || reservation.is_some() {
            // Keep a single exact-size allocation for ordinary packages.
            let mut bytes = vec![0; size as usize];
            if let Err(e) = file.read_exact(&mut bytes) {
                if e.kind() == ErrorKind::UnexpectedEof {
                    return Err(Error::new(
                        ErrorKind::InvalidData,
                        "EINTEGRITY: truncated cache entry",
                    ));
                }
                return Err(e);
            }
            if file.read(&mut [0])? != 0 {
                return Err(Error::new(
                    ErrorKind::InvalidData,
                    "EINTEGRITY: cache entry grew",
                ));
            }
            hash.check_data(&bytes)?;
            Ok(VerifiedContent {
                storage: SpooledData::InMemory(Cursor::new(bytes)),
                reservation,
                #[cfg(test)]
                cache_reflink: None,
                size,
                hash: hash.clone(),
            })
        } else {
            // Each filename binds a particular digest, including for SRI
            // alternatives. Another candidate may not occupy this slot.
            let exact = Integrity::parse(&hash.to_string())?;
            let mut snapshot = tempfile::tempfile()?;
            let cloned = clone_snapshot(&file, &snapshot);
            if cloned {
                // Verify the clone itself. A cache file may change even while
                // open, so extraction must never return to the source handle.
                snapshot.rewind()?;
                exact.check_stream(&mut snapshot, Some(size))?;
            } else {
                // Discard any partial clone and reuse the same private inode.
                snapshot.set_len(0)?;
                snapshot.rewind()?;
                let mut stream = IntegrityStream::new(&[&hash.algorithm])?;
                copy_snapshot(&mut stream, file, &mut snapshot)?;
                stream.finish(Some(&exact), Some(size))?;
            }
            snapshot.rewind()?;
            Ok(VerifiedContent {
                storage: SpooledData::OnDisk(snapshot),
                reservation: None,
                #[cfg(test)]
                cache_reflink: Some(cloned),
                hash: hash.clone(),
                size,
            })
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn declared_size_requires_eof_and_integrity_before_exposure() {
        let hash = modpkg_ssri::from_data(b"expected", "sha512").unwrap();
        let pin = Integrity::parse(&hash.to_string()).unwrap();
        for length in [0, 8] {
            let mut input = b"expected trailing data".as_slice();
            let original = input.len();
            let error = VerifiedContent::from_reader(&mut input, &pin, Some(length))
                .err()
                .unwrap();
            assert_eq!(
                error.to_string(),
                format!("EBADSIZE: expected {length} bytes, got {original}")
            );
            assert!(input.is_empty());
        }
        let wrong = VerifiedContent::from_reader(b"modified".as_slice(), &pin, Some(8))
            .err()
            .unwrap();
        assert!(wrong.to_string().starts_with("EINTEGRITY"));
        struct LateError;
        impl Read for LateError {
            fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
                Err(io::Error::other("late read failure"))
            }
        }
        let body = b"expected".as_slice().chain(LateError);
        let late = VerifiedContent::from_reader(body, &pin, Some(8))
            .err()
            .unwrap();
        assert_eq!(late.to_string(), "late read failure");
    }

    #[test]
    fn measure_declared_size_capacity() {
        let size = 3 * 1024 * 1024 + 137;
        let original = vec![0x31; size];
        let hash = modpkg_ssri::from_data(&original, "sha512").unwrap();
        let pin = Integrity::parse(&hash.to_string()).unwrap();
        let runs = if cfg!(debug_assertions) { 1 } else { 7 };
        let mut timings = [Vec::new(), Vec::new()];
        let mut capacities = [0, 0];
        for trial in 0..runs {
            for index in [trial % 2, 1 - trial % 2] {
                let length = (index == 1).then_some(size as u64);
                let start = std::time::Instant::now();
                let data = VerifiedContent::from_reader(original.as_slice(), &pin, length).unwrap();
                timings[index].push(start.elapsed().as_nanos());
                let SpooledData::InMemory(cursor) = &data.storage else {
                    panic!("small archive spilled");
                };
                capacities[index] = cursor.get_ref().capacity();
                assert_eq!(cursor.position(), 0);
                assert_eq!(cursor.get_ref(), &original);
                assert_eq!(data.digest(), &hash);
            }
        }
        assert_eq!(capacities[1], size);
        for values in &mut timings {
            values.sort_unstable();
        }
        println!(
            "verified_reader bytes={size} trials={runs} unknown_capacity={} known_capacity={} unknown_ns={} known_ns={}",
            capacities[0],
            capacities[1],
            timings[0][runs / 2],
            timings[1][runs / 2]
        );
    }

    #[test]
    fn disk_snapshot_batches_writes_and_preserves_the_final_byte() {
        struct Writes(Vec<usize>);
        impl io::Write for Writes {
            fn write(&mut self, input: &[u8]) -> io::Result<usize> {
                self.0.push(input.len());
                Ok(input.len())
            }

            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }

        let mut input = vec![0x41; MEMORY_LIMIT + 1];
        input[MEMORY_LIMIT] = 0x42;
        let hash = modpkg_ssri::from_data(&input, "sha512").unwrap();
        let pin = Integrity::parse(&hash.to_string()).unwrap();
        let mut stream = IntegrityStream::new(&["sha512"]).unwrap();
        let mut writes = Writes(Vec::new());
        copy_snapshot(&mut stream, input.as_slice(), &mut writes).unwrap();
        stream.finish(Some(&pin), Some(input.len() as u64)).unwrap();
        let block = if cfg!(any(target_os = "linux", target_os = "macos", windows)) {
            65536
        } else {
            8192
        };
        assert_eq!(writes.0.pop(), Some(1));
        assert_eq!(writes.0, vec![block; MEMORY_LIMIT / block]);
    }

    #[test]
    fn duplicate_disk_publish_skips_staging_and_repairs_changed_content() {
        let dir = tempfile::tempdir().unwrap();
        let cache = dir.path();
        let bytes = vec![0x41; MEMORY_LIMIT + 1];
        let hash = modpkg_ssri::from_data(&bytes, "sha512").unwrap();
        let pin = Integrity::parse(&hash.to_string()).unwrap();
        let size = Some(bytes.len() as u64);
        let mut snapshot = VerifiedContent::from_reader(&bytes[..], &pin, size).unwrap();
        assert!(snapshot.as_slice().is_none());
        snapshot.publish(cache).unwrap();
        let mut first = [0];
        snapshot.read_exact(&mut first).unwrap();
        snapshot
            .publish_disk(cache, |_| panic!("redundant disk staging"))
            .unwrap();
        let path = content_path(cache, &hash);
        std::fs::write(&path, vec![0x42; bytes.len()]).unwrap();
        let mut private = Vec::new();
        snapshot.read_to_end(&mut private).unwrap();
        assert_eq!(private, bytes);
        snapshot.publish(cache).unwrap();
        assert_eq!(std::fs::read(path).unwrap(), bytes);
    }

    #[test]
    fn archive_budget_falls_back_to_disk_and_releases_after_errors() {
        let dir = tempfile::tempdir().unwrap();
        let cache = dir.path();
        let bytes = vec![0x41; ARCHIVE_BUDGET / 2 + 1];
        let hash = modpkg_ssri::from_data(&bytes, "sha512").unwrap();
        let pin = Integrity::parse(&hash.to_string()).unwrap();
        crate::write(cache, &pin, &bytes).unwrap();
        assert!(Reservation::acquire(ARCHIVE_BUDGET as u64 + 1).is_none());
        let mut first = read_snapshot(cache, &pin, true).unwrap();
        assert!(first.reservation.is_some());
        assert!(first.as_slice().is_none());
        let other = read_snapshot(cache, &pin, true).unwrap();
        assert!(matches!(other.storage, SpooledData::OnDisk(_)));
        let path = content_path(cache, &hash);
        std::fs::write(&path, vec![0x42; bytes.len()]).unwrap();
        assert_eq!(other.into_bytes().unwrap(), bytes);
        let mut prefix = [0; 2];
        first.read_exact(&mut prefix).unwrap();
        assert_eq!(prefix, [0x41; 2]);
        first.rewind().unwrap();
        assert_eq!(first.into_bytes().unwrap(), bytes);
        assert!(read_snapshot(cache, &pin, true).is_err());
        assert_eq!(AVAILABLE.load(Relaxed), ARCHIVE_BUDGET);
        std::fs::write(path, &bytes).unwrap();
        let mut restored = read_verified_archive(cache, &pin).unwrap();
        assert_eq!(restored.reservation.is_some(), cfg!(windows));
        restored.publish(cache).unwrap();
        assert_eq!(restored.into_bytes().unwrap(), bytes);
    }

    #[test]
    fn large_cache_reads_verify_and_isolate_the_snapshot() {
        let cache = tempfile::tempdir().unwrap();
        let bytes = vec![0x41; MEMORY_LIMIT + 1];
        let hash = modpkg_ssri::from_data(&bytes, "sha512").unwrap();
        let pin = Integrity::parse(&hash.to_string()).unwrap();
        crate::write(cache.path(), &pin, &bytes).unwrap();
        let path = content_path(cache.path(), &hash);
        let snapshot = read_verified(cache.path(), &pin).unwrap();
        assert!(snapshot.as_slice().is_none());
        assert_eq!(snapshot.size(), bytes.len() as u64);

        // In-place writes distinguish private snapshots from shared handles
        // or hard links. A fresh lookup must reject equally sized bad bytes.
        std::fs::write(path, vec![0x42; bytes.len()]).unwrap();
        assert_eq!(snapshot.into_bytes().unwrap(), bytes);
        assert!(read_verified(cache.path(), &pin).is_err());
    }

    #[test]
    fn measure_verified_snapshot_and_isolation() {
        use std::{
            io::{SeekFrom, Write},
            time::Instant,
        };

        let cache = tempfile::tempdir().unwrap();
        let size = MEMORY_LIMIT + 4096;
        let original = vec![0x57; size];
        let hash = modpkg_ssri::from_data(&original, "sha512").unwrap();
        let pin = Integrity::parse(&hash.to_string()).unwrap();
        crate::write(cache.path(), &pin, &original).unwrap();
        let path = content_path(cache.path(), &hash);
        let mut source = File::options().write(true).open(&path).unwrap();
        source.sync_all().unwrap();

        let mut hits = 0;
        let mut elapsed = Vec::new();
        for trial in 0..7 {
            // Time the same lookup, snapshot and full verification used by
            // installs. Record the actual clone result, not filesystem type.
            let start = Instant::now();
            let snapshot = read_verified(cache.path(), &pin).unwrap();
            elapsed.push(start.elapsed().as_nanos());
            hits += usize::from(snapshot.cache_reflink.expect("disk cache read"));
            assert!(snapshot.as_slice().is_none());
            assert_eq!(snapshot.size(), size as u64);
            assert_eq!(snapshot.digest(), &hash);

            // Overwrite the original inode without changing its size. Move
            // through the file, including the first and last byte.
            let offset = (trial * (size - 1) / 6) as u64;
            source.seek(SeekFrom::Start(offset)).unwrap();
            source.write_all(&[0x58]).unwrap();
            assert_eq!(snapshot.into_bytes().unwrap(), original);
            if trial == 6 {
                let Err(error) = read_verified(cache.path(), &pin) else {
                    panic!("accepted modified snapshot source");
                };
                assert_eq!(error.kind(), ErrorKind::InvalidData);
            }
            source.seek(SeekFrom::Start(offset)).unwrap();
            source.write_all(&[0x57]).unwrap();
            source.sync_data().unwrap();
        }

        elapsed.sort_unstable();
        println!(
            "verified_snapshot bytes={size} trials=7 reflinks={hits} streamed={} median_ns={}",
            7 - hits,
            elapsed[3]
        );
        match std::env::var("MODPKG_EXPECT_MATERIALIZATION").as_deref() {
            Ok("reflink") => assert_eq!(hits, 7),
            Ok("copy") => assert_eq!(hits, 0),
            Ok(_) => panic!("unknown materialization expectation"),
            Err(_) => {}
        }
    }
}

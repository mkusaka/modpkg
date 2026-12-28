//! Short-lived extraction cache for repeated archives in a single install.
//! No installed path is ever used as a cache source. Different destinations
//! must remain independent through patches, bin repairs and lifecycle scripts.
use std::{
    borrow::Cow,
    collections::{HashMap, HashSet},
    fs::File,
    io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock},
};

#[cfg(unix)]
use std::os::unix::fs::{MetadataExt, PermissionsExt};

struct CachedFile {
    path: PathBuf,
    #[cfg(unix)]
    permissions: std::fs::Permissions,
}

struct Unpacked {
    archive: Box<[u8]>,
    dir: tempfile::TempDir,
    files: Vec<CachedFile>,
}

type Slot = Arc<OnceLock<Option<Unpacked>>>;

#[derive(Default)]
pub struct ExtractionCache {
    entries: Mutex<HashMap<String, Slot>>,
}

/// Group repeated archive candidates by their preferred digest. Metadata and
/// weaker alternatives can vary across aliases. This only selects a slot.
/// Every caller must verify the original pin, including all its alternatives.
pub fn archive_hint(pin: &str) -> Option<Cow<'_, str>> {
    if pin.len() > 4096 {
        return None;
    }
    if pin.bytes().any(|b| b == b'?' || b.is_ascii_whitespace()) {
        let integrity = modpkg_ssri::Integrity::parse(pin).ok()?;
        Some(Cow::Owned(integrity.preferred().to_string()))
    } else {
        Some(Cow::Borrowed(pin))
    }
}

impl ExtractionCache {
    /// Called after policy and integrity checks, only for repeated archives.
    pub fn extract(&self, pin: &str, data: &[u8], dest: &Path) -> io::Result<()> {
        if !dest.symlink_metadata()?.is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid extraction directory",
            ));
        }
        // Bound retained entries and always key by actual archive bytes.
        // Two valid alternatives in one SRI string need not be the same file.
        if data.len() > 4 * 1024 * 1024 {
            return super::extract(data, dest);
        }
        let Some(hint) = archive_hint(pin) else {
            return super::extract(data, dest);
        };
        let slot = {
            let mut entries = self.entries.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(slot) = entries.get(hint.as_ref()) {
                Arc::clone(slot)
            } else if entries.len() >= 8 {
                drop(entries);
                return super::extract(data, dest);
            } else {
                Arc::clone(entries.entry(hint.into_owned()).or_default())
            }
        };
        let cached = slot.get_or_init(|| {
            // Use a fresh directory, never an installed tree. Restrict Unix
            // access at creation, before writing any archive bytes.
            #[cfg(unix)]
            let dir = tempfile::Builder::new()
                .permissions(std::fs::Permissions::from_mode(0o700))
                .tempdir()
                .ok()?;
            #[cfg(not(unix))]
            let dir = tempfile::tempdir().ok()?;
            const MAX_FILES: usize = 4096;
            const MAX_BYTES: u64 = 32 * 1024 * 1024;
            let mode = super::ArchiveMode::Cache {
                bytes_left: MAX_BYTES,
                max_files: MAX_FILES,
            };
            let paths = super::extract_with_mode(data, dir.path(), mode).ok()?;
            if paths.len() > MAX_FILES {
                return None;
            }
            let mut remaining = MAX_BYTES;
            let mut files = Vec::with_capacity(paths.len());
            for path in paths {
                // Capture the final mode after duplicate handling and umask.
                // Once published, no extraction or lifecycle writes this tree.
                let meta = dir.path().join(&path).symlink_metadata().ok()?;
                if !meta.is_file() {
                    return None;
                }
                #[cfg(unix)]
                if meta.nlink() != 1 {
                    return None;
                }
                remaining = remaining.checked_sub(meta.len())?;
                files.push(CachedFile {
                    path,
                    #[cfg(unix)]
                    permissions: meta.permissions(),
                });
            }
            Some(Unpacked {
                archive: data.into(),
                dir,
                files,
            })
        });
        let Some(source) = cached else {
            // An unavailable temporary filesystem must not block an install.
            return super::extract(data, dest);
        };
        // The SRI hint locates a candidate. Verify exact identity before reuse
        // without hashing an already verified archive a second time.
        if source.archive.as_ref() != data {
            return super::extract(data, dest);
        }
        let mut dirs = HashSet::new();
        let mut buffer = PathBuf::new();
        for file in &source.files {
            let relative = &file.path;
            super::ensure_dirs(
                dest,
                relative.parent().unwrap_or(Path::new("")),
                &mut dirs,
                &mut buffer,
            )?;
            let source_path = super::destination(source.dir.path(), relative, &mut buffer);
            let mut input = File::open(source_path)?;
            let mut output = File::create_new(super::destination(dest, relative, &mut buffer))?;
            materialize(&mut input, &mut output)?;
            #[cfg(unix)]
            output.set_permissions(file.permissions.clone())?;
            #[cfg(not(unix))]
            output.set_permissions(input.metadata()?.permissions())?;
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Materialization {
    #[cfg(all(
        target_os = "linux",
        not(any(target_arch = "sparc", target_arch = "sparc64"))
    ))]
    Reflink,
    Copy,
}

fn materialize(input: &mut File, output: &mut File) -> io::Result<Materialization> {
    #[cfg(all(
        target_os = "linux",
        not(any(target_arch = "sparc", target_arch = "sparc64"))
    ))]
    if rustix::fs::ioctl_ficlone(&*output, &*input).is_ok() {
        return Ok(Materialization::Reflink);
    }
    io::copy(input, output)?;
    Ok(Materialization::Copy)
}

/// Consume a verified snapshot without allocating the entire tarball. Keep
/// small repeated archives eligible for the existing extraction cache.
pub fn extract_verified(
    mut content: modpkg_cacache::VerifiedContent,
    pin: &str,
    dest: &Path,
    cache: Option<&ExtractionCache>,
) -> io::Result<()> {
    if let Some(bytes) = content.as_slice() {
        return match cache {
            Some(cache) => cache.extract(pin, bytes, dest),
            None => super::extract(bytes, dest),
        };
    }
    if !dest.symlink_metadata()?.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid extraction directory",
        ));
    }
    content.rewind()?;
    super::unpack(
        io::BufReader::new(content),
        dest,
        super::ArchiveMode::Extract,
    )?;
    Ok(())
}

pub use modpkg_cacache::VerifiedContent;

/// A partial install must also preserve extraction modes and isolation.
#[cfg(target_os = "linux")]
pub fn matches_install(mut content: VerifiedContent, dest: &Path) -> io::Result<bool> {
    compare(&mut content, dest, true)
}

/// Require all regular files in the package to match the verified archive.
/// Nested dependencies, generated files and links force a clean installation.
pub fn matches_verified(mut content: VerifiedContent, dest: &Path) -> io::Result<bool> {
    compare(&mut content, dest, false)
}

fn compare(content: &mut VerifiedContent, dest: &Path, strict: bool) -> io::Result<bool> {
    use io::{BufRead, BufReader};
    if !dest.symlink_metadata()?.is_dir() {
        return Ok(false);
    }
    content.rewind()?;
    let mut reader = BufReader::new(content);
    let prefix = reader.fill_buf()?;
    let mut files = if !prefix.starts_with(&[0x1f, 0x8b]) && prefix.get(257..262) == Some(b"ustar")
    {
        super::visit_archive(reader, dest, super::ArchiveMode::Compare(strict))?
    } else {
        let reader = super::ArchiveDecoder::new(reader);
        super::visit_archive(reader, dest, super::ArchiveMode::Compare(strict))?
    };
    let mut dirs = HashSet::new();
    for file in &files {
        dirs.extend(
            file.ancestors()
                .skip(1)
                .filter(|p| !p.as_os_str().is_empty())
                .map(Path::to_owned),
        );
    }
    let mut pending = vec![PathBuf::new()];
    while let Some(path) = pending.pop() {
        #[cfg(unix)]
        if strict && dest.join(&path).symlink_metadata()?.mode() & 0o7777 != 0o755 {
            return Ok(false);
        }
        for item in dest.join(&path).read_dir()? {
            let item = item?;
            let rel = path.join(item.file_name());
            let kind = item.file_type()?;
            if kind.is_dir() && dirs.remove(&rel) {
                pending.push(rel);
            } else if !kind.is_file() || !files.remove(&rel) {
                return Ok(false);
            }
        }
    }
    Ok(files.is_empty() && dirs.is_empty())
}

pub(super) fn compare_file<R: io::Read>(
    dest: &Path,
    rel: &Path,
    entry: &mut tar::Entry<'_, R>,
    strict: bool,
) -> io::Result<()> {
    use io::Read;
    let path = dest.join(rel);
    for parent in rel.ancestors().skip(1) {
        if !dest.join(parent).symlink_metadata()?.is_dir() {
            return Err(io::Error::other("unexpected directory link"));
        }
    }
    let meta = path.symlink_metadata()?;
    if !meta.is_file() || entry.size() != meta.len() {
        return Err(io::Error::other("file metadata changed"));
    }
    #[cfg(unix)]
    if strict
        && (meta.nlink() != 1 || meta.mode() & 0o7777 != (0o644 | (entry.header().mode()? & 0o111)))
    {
        return Err(io::Error::other("file permissions or links changed"));
    }
    #[cfg(not(unix))]
    let _ = strict;
    let mut file = File::open(path)?;
    let mut actual = [0; 16384];
    let mut expected = [0; 16384];
    let mut left = entry.size();
    while left > 0 {
        let n = left.min(actual.len() as u64) as usize;
        entry.read_exact(&mut expected[..n])?;
        file.read_exact(&mut actual[..n])?;
        if actual[..n] != expected[..n] {
            return Err(io::Error::other("file contents changed"));
        }
        left -= n as u64;
    }
    Ok(())
}

#[cfg(all(
    test,
    target_os = "linux",
    not(any(target_arch = "sparc", target_arch = "sparc64"))
))]
mod replay;

#[cfg(all(test, target_os = "linux"))]
mod stage;

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[cfg(unix)]
    #[test]
    fn cached_alias_modes_follow_extraction_and_isolate_mutations() {
        use std::os::unix::fs::symlink;

        let mut tar = tar::Builder::new(Vec::new());
        for i in 0..8 {
            let mut header = tar::Header::new_gnu();
            header.set_size(4);
            header.set_mode(if i % 2 == 0 { 0o644 } else { 0o755 });
            header.set_cksum();
            let name = format!("package/alias-mode-{i}");
            tar.append_data(&mut header, name, &b"data"[..]).unwrap();
        }
        let mut link = tar::Header::new_gnu();
        link.set_entry_type(tar::EntryType::Symlink);
        link.set_size(0);
        link.set_mode(0o777);
        tar.append_link(&mut link, "package/link", "alias-mode-0")
            .unwrap();
        link.set_entry_type(tar::EntryType::Link);
        tar.append_link(&mut link, "package/hard", "package/alias-mode-0")
            .unwrap();
        let raw = tar.into_inner().unwrap();
        let mut gzip = flate2::read::GzEncoder::new(&raw[..], flate2::Compression::fast());
        let mut archive = Vec::new();
        io::copy(&mut gzip, &mut archive).unwrap();
        let pin = modpkg_ssri::from_data(&archive, "sha512").unwrap();
        let hint = pin.to_string();
        let cache = ExtractionCache::default();

        // Keep the reference and all mutable copies under a distinct parent
        // so a syscall trace can count private source metadata separately.
        let root = tempfile::Builder::new()
            .prefix("alias-check-target-")
            .tempdir()
            .unwrap();
        let dir = || tempfile::tempdir_in(root.path()).unwrap();
        let reference = dir();
        crate::extract(&archive, reference.path()).unwrap();
        let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
        for _ in 0..8 {
            let dest = dir();
            cache.extract(&hint, &archive, dest.path()).unwrap();
            for name in ["link", "hard"] {
                assert!(dest.path().join(name).symlink_metadata().is_err());
            }
            for i in 0..8 {
                let name = format!("alias-mode-{i}");
                let file = dest.path().join(&name);
                assert_eq!(mode(&file), mode(&reference.path().join(name)));
                assert_eq!(file.metadata().unwrap().nlink(), 1);
                assert_eq!(fs::read(&file).unwrap(), b"data");
                fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();
                fs::write(&file, b"edited").unwrap();
            }
        }

        let collision = dir();
        let original = reference.path().join("alias-mode-0");
        for i in 0..8 {
            let path = collision.path().join(format!("alias-mode-{i}"));
            symlink(&original, path).unwrap();
        }
        let result = cache.extract(&hint, &archive, collision.path());
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read(original).unwrap(), b"data");
        let slots = cache.entries.lock().unwrap();
        let private = slots[&hint].get().unwrap().as_ref().unwrap();
        assert_eq!(mode(private.dir.path()), 0o700);
        assert_eq!(private.files.len(), 8);
    }

    #[test]
    fn cache_budgets_stop_before_writing_the_excess_file() {
        use crate::{ArchiveMode, extract_with_mode};

        let mut tar = tar::Builder::new(Vec::new());
        for (path, bytes) in [
            ("package/.gitignore", b"old"),
            ("package/.npmignore", b"new"),
            ("package/lib/file", b"end"),
        ] {
            let mut header = tar::Header::new_ustar();
            header.set_size(3);
            header.set_mode(0o644);
            tar.append_data(&mut header, path, &bytes[..]).unwrap();
        }
        let raw = tar.into_inner().unwrap();
        let mut gzip = flate2::read::GzEncoder::new(&raw[..], flate2::Compression::fast());
        let mut compressed = Vec::new();
        io::copy(&mut gzip, &mut compressed).unwrap();
        for data in [&raw[..], &compressed[..]] {
            for (bytes_left, max_files, reason) in [(9, 1, "file"), (8, 2, "size")] {
                let mode = ArchiveMode::Cache {
                    bytes_left,
                    max_files,
                };
                let dir = tempfile::tempdir().unwrap();
                let error = extract_with_mode(data, dir.path(), mode).unwrap_err();
                assert_eq!(
                    error.to_string(),
                    format!("extraction cache {reason} limit exceeded")
                );
                assert_eq!(fs::read(dir.path().join(".npmignore")).unwrap(), b"new");
                assert!(!dir.path().join("lib").exists());
            }
            let mode = ArchiveMode::Cache {
                bytes_left: 9,
                max_files: 2,
            };
            let dir = tempfile::tempdir().unwrap();
            let files = extract_with_mode(data, dir.path(), mode).unwrap();
            assert_eq!(files.len(), 2);
            assert_eq!(fs::read(dir.path().join("lib/file")).unwrap(), b"end");
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn measure_oversized_cache_candidate() {
        use std::{io::Read, time::Instant};

        // Linux wchar counts bytes accepted by write syscalls, including
        // temporary files already removed by the time extraction returns.
        fn written() -> Option<u64> {
            fs::read_to_string("/proc/self/io")
                .ok()?
                .lines()
                .find_map(|line| line.strip_prefix("wchar: "))?
                .parse()
                .ok()
        }

        const SIZE: u64 = 33 * 1024 * 1024;
        let gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        let mut tar = tar::Builder::new(gzip);
        let mut header = tar::Header::new_gnu();
        header.set_size(SIZE);
        header.set_mode(0o644);
        header.set_cksum();
        tar.append_data(&mut header, "package/data", io::repeat(0x5a).take(SIZE))
            .unwrap();
        let archive = tar.into_inner().unwrap().finish().unwrap();
        assert!(archive.len() < 4 * 1024 * 1024);
        let hint = modpkg_ssri::from_data(&archive, "sha512")
            .unwrap()
            .to_string();
        let pin = modpkg_ssri::Integrity::parse(&hint).unwrap();
        let rounds = if cfg!(debug_assertions) { 1 } else { 3 };
        for trial in 1..=rounds {
            let out = tempfile::tempdir().unwrap();
            let cache = ExtractionCache::default();
            let before = written();
            let started = Instant::now();
            let content = VerifiedContent::from_reader(&archive[..], &pin, None).unwrap();
            extract_verified(content, &hint, out.path(), Some(&cache)).unwrap();
            let elapsed = started.elapsed().as_nanos();
            let writes = before.zip(written()).map(|(a, b)| b - a);
            let mut file = File::open(out.path().join("data")).unwrap();
            assert_eq!(file.metadata().unwrap().len(), SIZE);
            let mut chunk = [0u8; 16384];
            for _ in 0..SIZE / chunk.len() as u64 {
                file.read_exact(&mut chunk).unwrap();
                assert!(chunk.iter().all(|byte| *byte == 0x5a));
            }
            let slots = cache.entries.lock().unwrap();
            assert!(slots[&hint].get().unwrap().is_none());
            if let Some(writes) = writes {
                assert!(writes >= SIZE);
                println!(
                    "oversized_cache trial={trial} payload={SIZE} wchar={writes} elapsed_ns={elapsed}"
                );
            }
        }
    }

    #[test]
    fn measure_verified_alias_reuse() {
        use modpkg_cacache::{VerifiedContent, read_verified, remove_content};
        use std::time::Instant;

        // Time four independent aliases with a warm content cache. Include
        // verification on every read, initial population and tempdir teardown.
        let payload = vec![0x5a; 256 * 1024];
        let mut tar = tar::Builder::new(Vec::new());
        for i in 0..4 {
            let mut header = tar::Header::new_gnu();
            header.set_size(payload.len() as u64);
            header.set_mode(0o644);
            header.set_cksum();
            tar.append_data(&mut header, format!("package/lib/{i}.js"), &payload[..])
                .unwrap();
        }
        let raw = tar.into_inner().unwrap();
        let mut gzip = flate2::read::GzEncoder::new(&raw[..], flate2::Compression::fast());
        let mut archive = Vec::new();
        io::copy(&mut gzip, &mut archive).unwrap();
        let hash = modpkg_ssri::from_data(&archive, "sha512").unwrap();
        let hint = hash.to_string();
        let pin = modpkg_ssri::Integrity::parse(&hint).unwrap();
        let store = tempfile::tempdir().unwrap();
        modpkg_cacache::write(store.path(), &pin, &archive).unwrap();

        let mut samples = [Vec::new(), Vec::new()];
        for round in 0..7 {
            for reuse in [round % 2 == 0, round % 2 != 0] {
                let outputs = (0..4)
                    .map(|_| tempfile::tempdir().unwrap())
                    .collect::<Vec<_>>();
                let start = Instant::now();
                let cache = reuse.then(ExtractionCache::default);
                for dir in &outputs {
                    let content = read_verified(store.path(), &pin).unwrap();
                    extract_verified(content, &hint, dir.path(), cache.as_ref()).unwrap();
                }
                drop(cache);
                samples[usize::from(reuse)].push(start.elapsed().as_nanos());
                for dir in outputs {
                    for i in 0..4 {
                        let file = dir.path().join(format!("lib/{i}.js"));
                        assert_eq!(fs::read(&file).unwrap(), payload);
                        fs::write(file, b"patched alias").unwrap();
                    }
                }
            }
        }
        for (reuse, mut times) in samples.into_iter().enumerate() {
            times.sort_unstable();
            println!(
                "verified_alias reuse={reuse} archive_bytes={} aliases=4 trials=7 median_ns={}",
                archive.len(),
                times[3]
            );
        }

        // Even a populated extraction slot cannot replace verified content.
        let cache = ExtractionCache::default();
        let install = |dest: &Path| {
            let content = read_verified(store.path(), &pin)?;
            extract_verified(content, &hint, dest, Some(&cache))
        };
        let original = tempfile::tempdir().unwrap();
        install(original.path()).unwrap();
        {
            let entries = cache.entries.lock().unwrap();
            let source = entries[&hint].get().unwrap().as_ref().unwrap();
            assert_eq!(source.files.len(), 4);
            assert_eq!(source.archive.as_ref(), archive.as_slice());
        }
        assert!(remove_content(store.path(), &pin).unwrap());
        let fresh = tempfile::tempdir().unwrap();
        assert_eq!(
            install(fresh.path()).unwrap_err().kind(),
            io::ErrorKind::NotFound
        );
        archive[0] ^= 1;
        assert!(VerifiedContent::from_reader(&archive[..], &pin, None).is_err());
        assert!(fs::read_dir(fresh.path()).unwrap().next().is_none());
    }

    #[test]
    fn measure_materialization_and_verify_isolation() {
        use std::{
            io::{Seek, Write},
            time::Instant,
        };

        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("source");
        let target = root.path().join("target");
        let size = 4 * 1024 * 1024;
        let original = vec![0x57; size];
        let mut file = File::create(&source).unwrap();
        file.write_all(&original).unwrap();
        file.sync_all().unwrap();
        drop(file);
        let mut hits = 0;
        let mut elapsed = Vec::new();
        for _ in 0..7 {
            let mut input = File::open(&source).unwrap();
            let mut output = File::create_new(&target).unwrap();
            let start = Instant::now();
            let how = materialize(&mut input, &mut output).unwrap();
            elapsed.push(start.elapsed().as_nanos());
            hits += usize::from(how != Materialization::Copy);
            assert_eq!(fs::read(&target).unwrap(), original);
            // io::copy advances the cursor, whereas FICLONE does not.
            output.rewind().unwrap();
            output.write_all(b"changed").unwrap();
            drop(output);
            assert_eq!(&fs::read(&target).unwrap()[..7], b"changed");
            assert_eq!(fs::read(&source).unwrap(), original);
            fs::remove_file(&target).unwrap();
        }
        elapsed.sort_unstable();
        println!(
            "materialization bytes={size} trials=7 reflinks={hits} median_ns={}",
            elapsed[3]
        );
        match std::env::var("MODPKG_EXPECT_MATERIALIZATION").as_deref() {
            Ok("reflink") => assert_eq!(hits, 7),
            Ok("copy") => assert_eq!(hits, 0),
            Ok(_) => panic!("unknown materialization expectation"),
            Err(_) => {}
        }
    }

    #[test]
    fn materialized_files_survive_source_rewrites_and_truncation() {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("source");
        let target = root.path().join("target");
        for size in [0, 4095, 4097, 65547] {
            let original = vec![0x57; size];
            fs::write(&source, &original).unwrap();
            let mut input = File::open(&source).unwrap();
            let mut output = File::create_new(&target).unwrap();
            materialize(&mut input, &mut output).unwrap();
            drop(output);
            drop(input);
            fs::write(&source, b"replacement").unwrap();
            assert_eq!(fs::read(&target).unwrap(), original);
            fs::remove_file(&source).unwrap();
            assert_eq!(fs::read(&target).unwrap(), original);
            fs::remove_file(&target).unwrap();
        }
    }

    #[test]
    fn verified_comparison_rejects_drift_without_repairing_it() {
        let data = include_bytes!("../tests/fixtures/abbrev-1.1.1.tgz");
        let root = tempfile::tempdir().unwrap();
        let dir = root.path();
        super::super::extract(data, dir).unwrap();
        let raw = modpkg_ssri::from_data(data, "sha512").unwrap();
        let pin = modpkg_ssri::Integrity::parse(&raw.to_string()).unwrap();
        let current = || {
            let content =
                modpkg_cacache::VerifiedContent::from_reader(&data[..], &pin, None).unwrap();
            matches_verified(content, dir).unwrap_or(false)
        };
        assert!(current());
        fs::create_dir(dir.join("extra")).unwrap();
        assert!(!current());
        fs::remove_dir(dir.join("extra")).unwrap();
        fs::write(dir.join("extra"), "x").unwrap();
        assert!(!current());
        fs::remove_file(dir.join("extra")).unwrap();
        let file = dir.join("abbrev.js");
        let mut bytes = fs::read(&file).unwrap();
        bytes[1] ^= 1;
        fs::write(&file, &bytes).unwrap();
        assert!(!current());
        assert_eq!(fs::read(&file).unwrap(), bytes);
        fs::remove_file(&file).unwrap();
        assert!(!current());
        #[cfg(unix)]
        {
            bytes[1] ^= 1;
            let tmp = tempfile::tempdir().unwrap();
            let target = tmp.path().join("same");
            fs::write(&target, bytes).unwrap();
            std::os::unix::fs::symlink(target, file).unwrap();
            assert!(!current());
        }
    }

    #[test]
    fn aliases_share_one_unpacked_source_but_never_mutations() {
        let cache = ExtractionCache::default();
        let data = include_bytes!("../tests/fixtures/abbrev-1.1.1.tgz");
        let root = tempfile::tempdir().unwrap();
        std::thread::scope(|scope| {
            for i in 0..8 {
                let dest = root.path().join(i.to_string());
                let cache = &cache;
                scope.spawn(move || {
                    fs::create_dir(&dest).unwrap();
                    cache.extract("pin", data, &dest).unwrap();
                    let file = dest.join("abbrev.js");
                    let original = fs::read(&file).unwrap();
                    assert!(original.len() > 100);
                    fs::write(file, i.to_string()).unwrap();
                });
            }
        });
        let entries = cache.entries.lock().unwrap();
        assert_eq!(entries.len(), 1);
        let source = entries
            .values()
            .next()
            .unwrap()
            .get()
            .unwrap()
            .as_ref()
            .unwrap();
        assert!(
            source
                .dir
                .path()
                .join("abbrev.js")
                .metadata()
                .unwrap()
                .len()
                > 100
        );
        for i in 0..8 {
            assert_eq!(
                fs::read_to_string(root.path().join(format!("{i}/abbrev.js"))).unwrap(),
                i.to_string()
            );
        }
    }

    #[test]
    fn equivalent_sri_hints_share_one_slot_but_distinct_archives_never_share_files() {
        let cache = ExtractionCache::default();
        let data = include_bytes!("../tests/fixtures/abbrev-1.1.1.tgz");
        let primary = modpkg_ssri::from_data(data, "sha512").unwrap().to_string();
        let weak = modpkg_ssri::from_data(data, "sha256").unwrap();
        for pin in [
            primary.clone(),
            format!("{weak} {primary}"),
            format!("{primary}?alias"),
        ] {
            let dir = tempfile::tempdir().unwrap();
            modpkg_ssri::Integrity::parse(&pin)
                .unwrap()
                .check_data(data)
                .unwrap();
            cache.extract(&pin, data, dir.path()).unwrap();
            assert!(dir.path().join("abbrev.js").is_file());
        }

        // A single SRI value can authorize either of two different archives.
        let other = include_bytes!("../tests/fixtures/bin-good.tgz");
        let alternate = modpkg_ssri::from_data(other, "sha512").unwrap();
        let pin = format!("{primary} {alternate}");
        modpkg_ssri::Integrity::parse(&pin)
            .unwrap()
            .check_data(other)
            .unwrap();
        let dir = tempfile::tempdir().unwrap();
        cache.extract(&pin, other, dir.path()).unwrap();
        assert!(dir.path().join("script.js").is_file());
        assert!(!dir.path().join("abbrev.js").exists());
        assert_eq!(cache.entries.lock().unwrap().len(), 1);
    }

    #[test]
    fn errors_never_replace_existing_files() {
        let cache = ExtractionCache::default();
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("package.json");
        fs::write(&path, b"existing").unwrap();
        assert!(cache.extract("pin", b"bad archive", root.path()).is_err());
        let data = include_bytes!("../tests/fixtures/abbrev-1.1.1.tgz");
        assert_eq!(
            cache.extract("pin", data, root.path()).unwrap_err().kind(),
            io::ErrorKind::AlreadyExists
        );
        assert_eq!(fs::read(path).unwrap(), b"existing");
        let other = tempfile::tempdir().unwrap();
        let fresh = ExtractionCache::default();
        fresh.extract("hint", data, other.path()).unwrap();
        let bad = tempfile::tempdir().unwrap();
        assert!(fresh.extract("hint", b"invalid", bad.path()).is_err());
        assert_eq!(fs::read_dir(bad.path()).unwrap().count(), 0);
    }
}

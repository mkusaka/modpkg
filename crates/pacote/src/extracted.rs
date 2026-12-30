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
    #[cfg(unix)]
    len: u32,
}

struct Unpacked {
    archive: Box<[u8]>,
    dir: tempfile::TempDir,
    files: Vec<CachedFile>,
    conflicts: Vec<super::ArchiveConflict>,
    #[cfg(unix)]
    small: Option<Box<[u8]>>,
}

type Slot = Arc<OnceLock<Option<Unpacked>>>;

#[derive(Default)]
pub struct ExtractionCache {
    entries: Mutex<HashMap<String, Slot>>,
    #[cfg(all(test, unix))]
    disk_only: bool,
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
    // Only read final private files after filtering, duplicate handling and
    // metadata checks. A capture error leaves ordinary disk replay available.
    #[cfg(unix)]
    fn small_files(&self, root: &Path, files: &[CachedFile], total: u64) -> Option<Box<[u8]>> {
        use std::io::Read;
        #[cfg(test)]
        if self.disk_only {
            return None;
        }
        if total > 64 * 1024 {
            return None;
        }
        let mut bytes = vec![0; total as usize].into_boxed_slice();
        let mut rest = bytes.as_mut();
        let mut buffer = PathBuf::new();
        for file in files {
            let path = super::destination(root, &file.path, &mut buffer);
            let mut source = File::open(path).ok()?;
            let (chunk, tail) = rest.split_at_mut_checked(file.len as usize)?;
            source.read_exact(chunk).ok()?;
            if source.read(&mut [0]).ok()? != 0 {
                return None;
            }
            rest = tail;
        }
        Some(bytes)
    }

    /// Called after policy and integrity checks, only for repeated archives.
    pub fn extract(&self, pin: &str, data: &[u8], dest: &Path) -> io::Result<()> {
        self.extract_with_conflicts(pin, data, dest).map(drop)
    }

    fn extract_with_conflicts(
        &self,
        pin: &str,
        data: &[u8],
        dest: &Path,
    ) -> io::Result<Vec<super::ArchiveConflict>> {
        if !dest.symlink_metadata()?.is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid extraction directory",
            ));
        }
        // Bound retained entries and always key by actual archive bytes.
        // Two valid alternatives in one SRI string need not be the same file.
        if data.len() > 4 * 1024 * 1024 {
            return super::extract_with_conflicts(data, dest);
        }
        let Some(hint) = archive_hint(pin) else {
            return super::extract_with_conflicts(data, dest);
        };
        let slot = {
            let mut entries = self.entries.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(slot) = entries.get(hint.as_ref()) {
                Arc::clone(slot)
            } else if entries.len() >= 8 {
                drop(entries);
                return super::extract_with_conflicts(data, dest);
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
            let contents = super::extract_with_mode(data, dir.path(), mode).ok()?;
            let paths = contents.files;
            if paths.len() > MAX_FILES || contents.conflicts.len() > MAX_FILES {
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
                    #[cfg(unix)]
                    len: u32::try_from(meta.len()).ok()?,
                });
            }
            #[cfg(unix)]
            let small = self.small_files(dir.path(), &files, MAX_BYTES - remaining);
            Some(Unpacked {
                #[cfg(unix)]
                small,
                conflicts: contents.conflicts,
                archive: data.into(),
                dir,
                files,
            })
        });
        let Some(source) = cached else {
            // An unavailable temporary filesystem must not block an install.
            return super::extract_with_conflicts(data, dest);
        };
        // The SRI hint locates a candidate. Verify exact identity before reuse
        // without hashing an already verified archive a second time.
        if source.archive.as_ref() != data {
            return super::extract_with_conflicts(data, dest);
        }
        let mut dirs = HashSet::new();
        let mut buffer = PathBuf::new();
        #[cfg(unix)]
        let mut packed = source.small.as_deref();
        for file in &source.files {
            let relative = &file.path;
            super::ensure_dirs(
                dest,
                relative.parent().unwrap_or(Path::new("")),
                &mut dirs,
                &mut buffer,
            )?;
            #[cfg(unix)]
            if let Some(bytes) = packed {
                use std::io::Write;
                let (chunk, rest) = bytes.split_at(file.len as usize);
                packed = Some(rest);
                let mut output = File::create_new(super::destination(dest, relative, &mut buffer))?;
                output.write_all(chunk)?;
                output.set_permissions(file.permissions.clone())?;
                continue;
            }
            let source_path = super::destination(source.dir.path(), relative, &mut buffer);
            let mut input = File::open(source_path)?;
            let mut output = File::create_new(super::destination(dest, relative, &mut buffer))?;
            materialize(&mut input, &mut output)?;
            #[cfg(unix)]
            output.set_permissions(file.permissions.clone())?;
            #[cfg(not(unix))]
            output.set_permissions(input.metadata()?.permissions())?;
        }
        // Each alias receives its own diagnostics only after materialization.
        Ok(source.conflicts.clone())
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
    content: modpkg_cacache::VerifiedContent,
    pin: &str,
    dest: &Path,
    cache: Option<&ExtractionCache>,
) -> io::Result<()> {
    extract_verified_with_conflicts(content, pin, dest, cache).map(drop)
}

/// Report the same conflicts for streaming, in-memory and cached archives.
pub fn extract_verified_with_conflicts(
    mut content: modpkg_cacache::VerifiedContent,
    pin: &str,
    dest: &Path,
    cache: Option<&ExtractionCache>,
) -> io::Result<Vec<super::ArchiveConflict>> {
    if let Some(bytes) = content.as_slice() {
        return match cache {
            Some(cache) => cache.extract_with_conflicts(pin, bytes, dest),
            None => super::extract_with_conflicts(bytes, dest),
        };
    }
    if !dest.symlink_metadata()?.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid extraction directory",
        ));
    }
    content.rewind()?;
    let reader = io::BufReader::new(content);
    Ok(super::unpack(reader, dest, super::ArchiveMode::Extract)?.conflicts)
}

pub use modpkg_cacache::VerifiedContent;

/// A partial install must also preserve extraction modes and isolation.
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub fn matches_install(mut content: VerifiedContent, dest: &Path) -> io::Result<bool> {
    compare(&mut content, dest, true, None)
}

/// Check both complete payloads before retiring a parent and its only
/// nested dependency together. Neither archive may own the other's paths.
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub fn matches_install_with_child(
    mut parent: VerifiedContent,
    dest: &Path,
    leaf: &str,
    child: VerifiedContent,
) -> io::Result<bool> {
    compare(&mut parent, dest, true, Some((leaf, child)))
}

/// Require all regular files in the package to match the verified archive.
/// Nested dependencies, generated files and links force a clean installation.
pub fn matches_verified(mut content: VerifiedContent, dest: &Path) -> io::Result<bool> {
    compare(&mut content, dest, false, None)
}

fn compare(
    content: &mut VerifiedContent,
    dest: &Path,
    strict: bool,
    mut nested: Option<(&str, VerifiedContent)>,
) -> io::Result<bool> {
    if !dest.symlink_metadata()?.is_dir() {
        return Ok(false);
    }
    content.rewind()?;
    let reader = io::BufReader::new(content);
    let mut files = super::unpack(reader, dest, super::ArchiveMode::Compare(strict))?.files;
    let mut dirs = HashSet::new();
    for file in &files {
        // Each recorded directory already has all its ancestors. This
        // set is only for the final walk, never for metadata authorization.
        for parent in file.ancestors().skip(1) {
            if parent.as_os_str().is_empty() || dirs.contains(parent) {
                break;
            }
            dirs.insert(parent.to_owned());
        }
    }
    let mut buffer = PathBuf::new();
    let mut relative = PathBuf::new();
    let mut pending = vec![PathBuf::new()];
    while let Some(path) = pending.pop() {
        let dir = super::destination(dest, &path, &mut buffer);
        #[cfg(unix)]
        if strict && dir.symlink_metadata()?.mode() & 0o7777 != 0o755 {
            return Ok(false);
        }
        for item in dir.read_dir()? {
            let item = item?;
            let name = item.file_name();
            let rel = super::destination(&path, Path::new(&name), &mut relative);
            let kind = item.file_type()?;
            if rel == Path::new("node_modules")
                && let Some((leaf, mut child)) = nested.take()
            {
                if !kind.is_dir() || dirs.contains(rel) {
                    return Ok(false);
                }
                let modules = item.path();
                let meta = modules.symlink_metadata()?;
                if !meta.is_dir() {
                    return Ok(false);
                }
                #[cfg(unix)]
                if meta.mode() & 0o7777 != 0o755 {
                    return Ok(false);
                }
                let mut entries = modules.read_dir()?;
                let Some(only) = entries.next().transpose()? else {
                    return Ok(false);
                };
                if only.file_name() != leaf
                    || entries.next().is_some()
                    || !only.file_type()?.is_dir()
                    || !compare(&mut child, &only.path(), true, None)?
                {
                    return Ok(false);
                }
                continue;
            }
            if kind.is_dir() && dirs.remove(rel) {
                pending.push(rel.to_owned());
            } else if !kind.is_file() || !files.remove(rel) {
                return Ok(false);
            }
        }
    }
    Ok(nested.is_none() && files.is_empty() && dirs.is_empty())
}

pub(super) fn compare_file<R: io::Read>(
    dest: &Path,
    rel: &Path,
    entry: &mut tar::Entry<'_, R>,
    strict: bool,
    buffer: &mut PathBuf,
) -> io::Result<()> {
    use io::Read;
    for parent in rel.ancestors().skip(1) {
        let directory = super::destination(dest, parent, buffer);
        if !directory.symlink_metadata()?.is_dir() {
            return Err(io::Error::other("unexpected directory link"));
        }
    }
    let path = super::destination(dest, rel, buffer);
    let meta = path.symlink_metadata()?;
    if !meta.is_file() || entry.size() != meta.len() {
        return Err(io::Error::other("file metadata changed"));
    }
    #[cfg(unix)]
    if strict
        && (meta.nlink() != 1
            || meta.mode() & 0o7777 != (0o644 | (super::package_mode(entry.header())? & 0o111)))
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

#[cfg(target_os = "linux")]
pub mod stage;

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[cfg(unix)]
    #[test]
    fn measure_small_alias_replay() {
        use std::time::Instant;
        for (count, size) in [(16, 4096), (4, 256 * 1024), (1, 4 * 1024 * 1024)] {
            let gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
            let mut tar = tar::Builder::new(gzip);
            for index in 0..count {
                let mut header = tar::Header::new_gnu();
                header.set_size(size as u64);
                header.set_mode(if index % 2 == 0 { 0o644 } else { 0o755 });
                header.set_cksum();
                tar.append_data(
                    &mut header,
                    format!("package/lib/{index}"),
                    &vec![index as u8; size][..],
                )
                .unwrap();
            }
            let archive = tar.into_inner().unwrap().finish().unwrap();
            let hint = modpkg_ssri::from_data(&archive, "sha512")
                .unwrap()
                .to_string();
            let pin = modpkg_ssri::Integrity::parse(&hint).unwrap();
            let reference = tempfile::tempdir().unwrap();
            crate::extract(&archive, reference.path()).unwrap();
            let small = size * count <= 65536;
            let aliases: &[usize] = if small { &[2, 3, 4, 8] } else { &[2, 3] };
            let labels: &[&str] = if small {
                &["extract", "disk", "packed"]
            } else {
                &["extract", "disk"]
            };
            let trials = if small { 9 } else { 10 };
            for &aliases in aliases {
                let mut samples = [Vec::new(), Vec::new(), Vec::new()];
                for round in 0..trials {
                    for offset in 0..labels.len() {
                        // Rotate direct extraction, prior disk replay and packed replay.
                        let mode = (round + offset) % labels.len();
                        let disk_only = mode == 1;
                        let outputs: Vec<_> =
                            (0..aliases).map(|_| tempfile::tempdir().unwrap()).collect();
                        let start = Instant::now();
                        let cache = ExtractionCache {
                            disk_only,
                            ..Default::default()
                        };
                        for out in &outputs {
                            let content =
                                VerifiedContent::from_reader(&archive[..], &pin, None).unwrap();
                            extract_verified(
                                content,
                                &hint,
                                out.path(),
                                (mode != 0).then_some(&cache),
                            )
                            .unwrap();
                        }
                        if mode != 0 {
                            let entries = cache.entries.lock().unwrap();
                            let entry = entries[&hint].get().unwrap().as_ref().unwrap();
                            assert_eq!(
                                entry.small.as_ref().map(|v| v.len()),
                                (!disk_only).then_some(count * size)
                            );
                        }
                        drop(cache);
                        samples[mode].push(start.elapsed().as_nanos());
                        for out in outputs {
                            for i in 0..count {
                                let file = format!("lib/{i}");
                                let path = out.path().join(&file);
                                assert_eq!(fs::read(&path).unwrap(), vec![i as u8; size]);
                                assert_eq!(
                                    path.metadata().unwrap().mode(),
                                    reference.path().join(file).metadata().unwrap().mode()
                                );
                                fs::write(path, b"patched").unwrap();
                            }
                        }
                    }
                }
                for (label, mut values) in labels.iter().zip(samples) {
                    values.sort_unstable();
                    println!(
                        "small_alias mode={label} aliases={aliases} files={count} bytes={size} trials={trials} median_ns={}",
                        (values[(trials - 1) / 2] + values[trials / 2]) / 2
                    );
                }
            }
        }
    }
    #[cfg(unix)]
    #[test]
    fn small_alias_replay_respects_final_paths_and_expanded_limit() {
        for size in [65536, 65537] {
            let mut tar = tar::Builder::new(Vec::new());
            let contents = vec![b'x'; size];
            for (name, data) in [
                ("lib/empty", b"".as_slice()),
                ("lib/.gitignore", b"old".as_slice()),
                ("lib/.npmignore", contents.as_slice()),
            ] {
                let mut header = tar::Header::new_gnu();
                header.set_size(data.len() as u64);
                header.set_mode(0o644);
                header.set_cksum();
                tar.append_data(&mut header, format!("package/{name}"), data)
                    .unwrap();
            }
            let data = tar.into_inner().unwrap();
            let cache = ExtractionCache::default();
            let hint = modpkg_ssri::from_data(&data, "sha512").unwrap().to_string();
            for _ in 0..2 {
                let dest = tempfile::tempdir().unwrap();
                cache.extract(&hint, &data, dest.path()).unwrap();
                let dir = dest.path().join("lib");
                assert!(!dir.join(".gitignore").exists());
                assert!(fs::read(dir.join("empty")).unwrap().is_empty());
                assert_eq!(fs::read(dir.join(".npmignore")).unwrap(), contents);
                fs::write(dir.join(".npmignore"), b"edited").unwrap();
            }
            // Both capture strategies must reject a pre-existing parent
            // symlink even when the target contains no colliding files.
            let outside = tempfile::tempdir().unwrap();
            let dest = tempfile::tempdir().unwrap();
            std::os::unix::fs::symlink(outside.path(), dest.path().join("lib")).unwrap();
            assert!(cache.extract(&hint, &data, dest.path()).is_err());
            assert_eq!(fs::read_dir(outside.path()).unwrap().count(), 0);

            let entries = cache.entries.lock().unwrap();
            let slot = entries[&hint].get().unwrap().as_ref().unwrap();
            assert_eq!(slot.small.is_some(), size == 65536);
        }
    }

    #[cfg(unix)]
    #[test]
    fn small_capture_requires_all_private_files_at_the_recorded_size() {
        let root = tempfile::tempdir().unwrap();
        let cache = ExtractionCache::default();
        let files = ["first", "second"].map(|name| CachedFile {
            path: name.into(),
            permissions: fs::Permissions::from_mode(0o644),
            len: 4,
        });
        fs::write(root.path().join("first"), b"data").unwrap();
        let capture = || cache.small_files(root.path(), &files, 8);
        assert!(capture().is_none());
        let second = root.path().join("second");
        for changed in ["abc", "abcde"] {
            fs::write(&second, changed).unwrap();
            assert!(capture().is_none());
        }
        fs::write(second, b"abcd").unwrap();
        assert_eq!(capture().unwrap().as_ref(), b"dataabcd");
    }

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
            let files = extract_with_mode(data, dir.path(), mode).unwrap().files;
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
    fn comparison_checks_shared_and_sibling_directories() {
        let mut tar = tar::Builder::new(Vec::new());
        for name in ["a/deep/b/c", "a/deep/b/d", "a/x", "top", "z/deep/b/c"] {
            let mut header = tar::Header::new_ustar();
            header.set_size(4);
            header.set_mode(0o644);
            header.set_cksum();
            tar.append_data(&mut header, format!("package/{name}"), &b"data"[..])
                .unwrap();
        }
        let bytes = tar.into_inner().unwrap();
        let hash = modpkg_ssri::from_data(&bytes, "sha512").unwrap();
        let pin = modpkg_ssri::Integrity::parse(&hash.to_string()).unwrap();
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("package");
        fs::create_dir(&dir).unwrap();
        crate::extract(&bytes, &dir).unwrap();
        let current = || {
            let snapshot = VerifiedContent::from_reader(bytes.as_slice(), &pin, None).unwrap();
            matches_verified(snapshot, &dir).unwrap_or(false)
        };
        assert!(current());
        let extra = dir.join("a/deep/b/extra");
        fs::create_dir(&extra).unwrap();
        assert!(!current());
        fs::remove_dir(extra).unwrap();
        assert!(current());
        #[cfg(unix)]
        {
            let original = dir.join("a/deep");
            let outside = root.path().join("outside");
            fs::rename(&original, &outside).unwrap();
            std::os::unix::fs::symlink(&outside, &original).unwrap();
            assert!(!current());
            assert!(original.is_symlink());
            assert_eq!(fs::read(outside.join("b/d")).unwrap(), b"data");
        }
    }

    // PERF-008: extend the verified comparison to one independently pinned child.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn nested_install_requires_both_archives_and_exact_membership() {
        use std::os::unix::fs::{PermissionsExt, symlink};

        let data = include_bytes!("../tests/fixtures/abbrev-1.1.1.tgz");
        let raw = modpkg_ssri::from_data(data, "sha512").unwrap();
        let pin = modpkg_ssri::Integrity::parse(&raw.to_string()).unwrap();
        let source = || VerifiedContent::from_reader(&data[..], &pin, None).unwrap();
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("parent");
        let modules = root.join("node_modules");
        let child = modules.join("leaf");
        fs::create_dir(&root).unwrap();
        super::super::extract(data, &root).unwrap();
        let matches =
            || matches_install_with_child(source(), &root, "leaf", source()).unwrap_or(false);
        assert!(!matches());
        fs::create_dir_all(&child).unwrap();
        super::super::extract(data, &child).unwrap();
        for dir in [&root, &modules, &child] {
            fs::set_permissions(dir, fs::Permissions::from_mode(0o755)).unwrap();
        }
        assert!(matches());
        assert!(!matches_install(source(), &root).unwrap());
        for dir in [&root, &child] {
            let file = dir.join("abbrev.js");
            let original = fs::read(&file).unwrap();
            let mut changed = original.clone();
            changed[0] ^= 1;
            fs::write(&file, changed).unwrap();
            assert!(!matches());
            fs::write(&file, original).unwrap();
            assert!(matches());
        }
        fs::create_dir(modules.join("extra")).unwrap();
        assert!(!matches());
        fs::remove_dir(modules.join("extra")).unwrap();
        fs::set_permissions(&modules, fs::Permissions::from_mode(0o700)).unwrap();
        assert!(!matches());
        fs::set_permissions(&modules, fs::Permissions::from_mode(0o755)).unwrap();
        let outside = temp.path().join("outside");
        fs::rename(&child, &outside).unwrap();
        symlink(&outside, &child).unwrap();
        assert!(!matches());
        fs::remove_file(&child).unwrap();
        assert!(!matches());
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

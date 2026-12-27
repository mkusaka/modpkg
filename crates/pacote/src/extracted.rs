//! Short-lived extraction cache for repeated archives in a single install.
//! No installed path is ever used as a cache source. Different destinations
//! must remain independent through patches, bin repairs and lifecycle scripts.
use std::{
    collections::{HashMap, HashSet},
    fs::File,
    io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock},
};

struct Unpacked {
    archive: Box<[u8]>,
    dir: tempfile::TempDir,
    files: HashSet<PathBuf>,
}

type Slot = Arc<OnceLock<Option<Unpacked>>>;

#[derive(Default)]
pub struct ExtractionCache {
    entries: Mutex<HashMap<String, Slot>>,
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
        if data.len() > 4 * 1024 * 1024 || pin.len() > 4096 {
            return super::extract(data, dest);
        }
        let slot = {
            let mut entries = self.entries.lock().unwrap_or_else(|e| e.into_inner());
            if entries.len() >= 8 && !entries.contains_key(pin) {
                drop(entries);
                return super::extract(data, dest);
            }
            Arc::clone(entries.entry(pin.to_owned()).or_default())
        };
        let cached = slot.get_or_init(|| {
            let dir = tempfile::tempdir().ok()?;
            let files = super::extract_files(data, dir.path()).ok()?;
            if files.len() > 4096 {
                return None;
            }
            let mut remaining = 32 * 1024 * 1024_u64;
            for path in &files {
                remaining = remaining.checked_sub(dir.path().join(path).metadata().ok()?.len())?;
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
        for relative in &source.files {
            super::ensure_dirs(dest, relative.parent().unwrap_or(Path::new("")), &mut dirs)?;
            let mut input = File::open(source.dir.path().join(relative))?;
            let mut output = File::create_new(dest.join(relative))?;
            materialize(&mut input, &mut output)?;
            output.set_permissions(input.metadata()?.permissions())?;
        }
        Ok(())
    }
}

fn materialize(input: &mut File, output: &mut File) -> io::Result<()> {
    #[cfg(all(
        target_os = "linux",
        not(any(target_arch = "sparc", target_arch = "sparc64"))
    ))]
    if rustix::fs::ioctl_ficlone(&*output, &*input).is_ok() {
        return Ok(());
    }
    io::copy(input, output)?;
    Ok(())
}

/// Consume a verified snapshot without allocating the entire tarball. Keep
/// small repeated archives eligible for the existing extraction cache.
pub fn extract_verified(
    content: modpkg_cacache::VerifiedContent,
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
    use io::{BufRead, BufReader};
    let mut reader = BufReader::new(content);
    let prefix = reader.fill_buf()?;
    if !prefix.starts_with(&[0x1f, 0x8b]) && prefix.get(257..262) == Some(b"ustar") {
        super::unpack(reader, dest)?;
    } else {
        super::unpack(flate2::bufread::GzDecoder::new(reader), dest)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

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

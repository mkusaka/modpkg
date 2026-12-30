//! cacache/lib/util/cache-dir.js and lib/util/tmp.js.
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

pub const TAG_CONTENT: &str = "Signature: 8a477f597d28d172789f06886806bc55\n# This file is a cache directory tag created by cacache.\n# For information about cache directory tags, see https://bford.info/cachedir/\n";

pub fn mkdir(cache: &Path) -> io::Result<()> {
    fs::create_dir_all(cache)?;
    write_tag(fs::File::create_new(cache.join("CACHEDIR.TAG")))
}

fn write_tag(file: io::Result<fs::File>) -> io::Result<()> {
    match file {
        Ok(mut file) => file.write_all(TAG_CONTENT.as_bytes()),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Ok(()),
        Err(e) => Err(e),
    }
}

pub(crate) fn staging(cache: &Path) -> io::Result<PathBuf> {
    mkdir(cache)?;
    let dir = cache.join("tmp");
    fs::create_dir_all(&dir)?;
    if !dir.symlink_metadata()?.is_dir() {
        return Err(io::Error::other("expected cache tmp directory"));
    }
    Ok(dir)
}

fn check_prefix(prefix: &str) -> io::Result<()> {
    if prefix.contains(['/', '\\', ':', '\0']) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid tmp prefix",
        ));
    }
    Ok(())
}

/// The TempDir guard disposes of its contents on success and early return.
pub fn temp_dir(cache: &Path, prefix: &str) -> io::Result<tempfile::TempDir> {
    check_prefix(prefix)?;
    tempfile::Builder::new()
        .prefix(prefix)
        .tempdir_in(staging(cache)?)
}

/// Run a callback in a temporary cache directory. Its result survives
/// best-effort cleanup on both success and failure, as in cacache.withTmp.
pub fn with_tmp<T>(
    cache: &Path,
    prefix: &str,
    callback: impl FnOnce(&Path) -> io::Result<T>,
) -> io::Result<T> {
    let dir = temp_dir(cache, prefix)?;
    callback(dir.path())
}

/// Only descend through directories under the caller's cache root. For
/// removal, a missing intermediate directory means the entry is absent.
pub(crate) fn check_parent(cache: &Path, file: &Path, create: bool) -> io::Result<bool> {
    let relative = file
        .parent()
        .and_then(|parent| parent.strip_prefix(cache).ok())
        .ok_or_else(|| io::Error::other("invalid cache path"))?;
    let mut path = cache.to_owned();
    for component in relative.components() {
        let std::path::Component::Normal(name) = component else {
            return Err(io::Error::other("invalid cache component"));
        };
        path.push(name);
        match path.symlink_metadata() {
            Ok(m) if m.is_dir() => continue,
            Ok(_) => return Err(io::Error::other("expected a cache directory")),
            Err(e) if e.kind() == io::ErrorKind::NotFound && !create => return Ok(false),
            Err(e) if e.kind() == io::ErrorKind::NotFound => match fs::create_dir(&path) {
                Ok(()) => (),
                Err(e)
                    if e.kind() == io::ErrorKind::AlreadyExists
                        && path.symlink_metadata()?.is_dir() => {}
                Err(e) => return Err(e),
            },
            Err(e) => return Err(e),
        }
    }
    Ok(true)
}

/// Return a candidate name without creating a cache or reserving the file.
/// As in cacache, callers must use exclusive creation to claim the path.
pub fn tmp_name(cache: &Path, prefix: &str) -> io::Result<PathBuf> {
    check_prefix(prefix)?;
    // npm/cacache lib/util/tmp.js uses crypto.randomUUID (version 4).
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|_| io::Error::other("cannot generate temporary name"))?;
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let hex = format!("{:032x}", u128::from_be_bytes(bytes));
    let sep = if prefix.is_empty() { "" } else { "-" };
    let name = format!(
        "{prefix}{sep}{}-{}-{}-{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..]
    );
    Ok(cache.join("tmp").join(name))
}

#[cfg(test)]
mod tests {
    // npm/cacache v21.0.1 test/util/tmp.js "tmpName returns a path inside
    // tmp" and "tmpName applies prefix".
    #[test]
    fn tmp_name_is_a_uuid_without_filesystem_side_effects() {
        let root = tempfile::tempdir().unwrap();
        let cache = root.path().join("cache");
        for prefix in ["", "my-prefix"] {
            let path = super::tmp_name(&cache, prefix).unwrap();
            assert_eq!(path.parent().unwrap(), cache.join("tmp"));
            assert_ne!(path, super::tmp_name(&cache, prefix).unwrap());
            let name = path.file_name().unwrap().to_str().unwrap();
            let id = if prefix.is_empty() {
                name
            } else {
                name.strip_prefix("my-prefix-").unwrap()
            };
            assert_eq!(id.len(), 36);
            for i in [8, 13, 18, 23] {
                assert_eq!(id.as_bytes()[i], b'-');
            }
            assert_eq!(id.as_bytes()[14], b'4');
            assert!(matches!(id.as_bytes()[19], b'8' | b'9' | b'a' | b'b'));
        }
        assert!(super::tmp_name(&cache, "../escape").is_err());
        assert!(!cache.exists());
    }

    // npm/cacache v21.0.1 test/util/tmp.js "provides a utility that does
    // resource disposal on tmp" and "withTmp should accept both opts and cb params".
    #[test]
    fn with_tmp_disposes_the_child_and_preserves_the_callback_result() {
        let root = tempfile::tempdir().unwrap();
        let cache = root.path().join("cache");
        for prefix in ["", "foo"] {
            let dir = super::with_tmp(&cache, prefix, |dir| {
                assert!(dir.is_dir());
                let name = dir.file_name().unwrap().to_string_lossy();
                assert!(name.starts_with(prefix));
                std::fs::write(dir.join("work"), b"done")?;
                Ok(dir.to_owned())
            })
            .unwrap();
            assert!(!dir.exists());
            assert!(cache.join("tmp").is_dir());
        }
        let error = super::with_tmp(&cache, "", |dir| {
            std::fs::write(dir.join("work"), b"partial")?;
            Err::<(), _>(std::io::Error::other("callback failed"))
        })
        .unwrap_err();
        assert_eq!(error.to_string(), "callback failed");
        assert_eq!(cache.join("tmp").read_dir().unwrap().count(), 0);
    }

    #[test]
    fn tag_permission_error() {
        let error = std::io::ErrorKind::PermissionDenied;
        assert_eq!(
            super::write_tag(Err(error.into())).unwrap_err().kind(),
            error
        );
    }
}

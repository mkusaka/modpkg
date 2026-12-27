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

/// The TempDir guard disposes of its contents on success and early return.
pub fn temp_dir(cache: &Path, prefix: &str) -> io::Result<tempfile::TempDir> {
    if prefix.contains(['/', '\\', ':', '\0']) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid tmp prefix",
        ));
    }
    tempfile::Builder::new()
        .prefix(prefix)
        .tempdir_in(staging(cache)?)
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

/// Allocate a unique candidate name. The caller must still use create_new
/// to reserve the path, since the placeholder is removed before return.
pub fn tmp_name(cache: &Path, prefix: &str) -> io::Result<PathBuf> {
    let prefix = if prefix.is_empty() {
        String::new()
    } else {
        format!("{prefix}-")
    };
    let tmp = temp_dir(cache, &prefix)?;
    let path = tmp.path().to_owned();
    tmp.close()?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    #[test]
    fn tag_permission_error() {
        let error = std::io::ErrorKind::PermissionDenied;
        assert_eq!(
            super::write_tag(Err(error.into())).unwrap_err().kind(),
            error
        );
    }
}

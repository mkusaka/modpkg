//! Frozen tarball fetch and extraction subset of pacote/lib/fetcher.js.
pub mod file;
pub mod git;
pub mod registry;
pub mod remote;
// &[u8] already implements BufRead. Decode verified tarballs directly
// without allocating another input buffer and copying the compressed bytes.
use flate2::bufread::GzDecoder;
use modpkg_ssri::Integrity;
use std::{
    fs,
    io::{self, Error, ErrorKind},
    path::{Component, Path, PathBuf},
};

pub fn tarball(url: &str, sri: &str, cache: &Path, offline: bool) -> io::Result<Vec<u8>> {
    cached_tarball(sri, cache, offline, || modpkg_npm_registry_fetch::get(url))
}
pub fn tarball_with_config(url: &str, sri: &str, c: &modpkg_config::Config) -> io::Result<Vec<u8>> {
    cached_tarball(sri, &c.cache(), c.offline(), || {
        modpkg_npm_registry_fetch::get_with_config(url, c)
    })
}
fn cached_tarball(
    sri: &str,
    cache: &Path,
    offline: bool,
    fetch: impl FnOnce() -> io::Result<Vec<u8>>,
) -> io::Result<Vec<u8>> {
    let key = Integrity::parse(sri)?;
    match modpkg_cacache::read(cache, &key) {
        Ok(data) => return Ok(data),
        Err(e) if e.kind() == ErrorKind::NotFound && offline => {
            return Err(Error::new(ErrorKind::NotFound, "ENOTCACHED"));
        }
        Err(e) if !offline && matches!(e.kind(), ErrorKind::NotFound | ErrorKind::InvalidData) => {}
        Err(e) => return Err(e),
    }
    let data = fetch()?;
    modpkg_cacache::write(cache, &key, &data)?;
    Ok(data)
}
fn stripped(path: &Path) -> io::Result<PathBuf> {
    let mut parts = path.components();
    let bad = || Error::new(ErrorKind::InvalidData, "invalid tarball path");
    if !matches!(parts.next(), Some(Component::Normal(_))) {
        return Err(bad());
    }
    let mut out = PathBuf::new();
    for part in parts {
        let Component::Normal(name) = part else {
            return Err(bad());
        };
        if name.to_string_lossy().contains(['\\', ':']) {
            return Err(bad());
        }
        out.push(name)
    }
    Ok(out)
}
/// Destination must be a freshly created staging directory.
pub fn extract(data: &[u8], dest: &Path) -> io::Result<()> {
    let mut archive = tar::Archive::new(GzDecoder::new(data));
    let mut remaining = 1024_u64 * 1024 * 1024;
    for entry in archive.entries()? {
        let mut entry = entry?;
        let kind = entry.header().entry_type();
        if !kind.is_dir() && !kind.is_file() {
            return Err(Error::new(
                ErrorKind::InvalidData,
                "unsupported archive entry",
            ));
        }
        let rel = stripped(&entry.path()?)?;
        let path = dest.join(&rel);
        if kind.is_dir() {
            fs::create_dir_all(path)?;
            continue;
        }
        if rel.as_os_str().is_empty() {
            return Err(Error::other("missing file name"));
        }
        remaining = remaining
            .checked_sub(entry.size())
            .ok_or_else(|| Error::other("unpacked size limit exceeded"))?;
        fs::create_dir_all(path.parent().unwrap())?;
        let mut file = fs::File::create_new(&path)?;
        io::copy(&mut entry, &mut file)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if entry.header().mode()? & 0o111 != 0 {
                file.set_permissions(fs::Permissions::from_mode(0o755))?
            }
        }
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn paths() {
        assert_eq!(
            stripped(Path::new("package/lib/test.js")).unwrap(),
            Path::new("lib/test.js")
        );
        for s in ["../a", "/a", "package/../../x", "package/c:/x"] {
            assert!(stripped(Path::new(s)).is_err())
        }
    }
}

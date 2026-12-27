//! Content verification from cacache/lib/verify.js. Retain unindexed objects:
//! modpkg stores locked tarballs by digest without an npm index reference.
use modpkg_ssri::Integrity;
use std::{
    fs,
    io::{ErrorKind, Result},
    path::Path,
};

#[derive(Default, Debug, PartialEq, Eq)]
pub struct VerifyStats {
    pub verified_content: u64,
    pub kept_size: u64,
    pub bad_content_count: u64,
    pub reclaimed_size: u64,
}

pub fn verify(cache: &Path) -> Result<VerifyStats> {
    scan(cache, verify_content)
}
pub(super) fn scan(
    cache: &Path,
    mut inspect: impl FnMut(&Path, &Integrity, &mut VerifyStats) -> Result<()>,
) -> Result<VerifyStats> {
    let mut stats = VerifyStats::default();
    let root = cache.join("content-v2");
    match root.symlink_metadata() {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(stats),
        Ok(meta) if !meta.is_dir() => return Ok(stats),
        Err(e) => return Err(e),
        _ => {}
    }
    for algo in fs::read_dir(root)? {
        let algo = algo?;
        if !algo.file_type()?.is_dir() {
            continue;
        }
        let name = algo.file_name();
        let Some(algorithm) = name.to_str() else {
            continue;
        };
        if !matches!(algorithm, "sha1" | "sha256" | "sha384" | "sha512") {
            continue;
        }
        verify_bucket(&algo.path(), algorithm, "", &mut stats, &mut inspect)?;
    }
    Ok(stats)
}
fn verify_bucket(
    dir: &Path,
    algorithm: &str,
    prefix: &str,
    stats: &mut VerifyStats,
    inspect: &mut impl FnMut(&Path, &Integrity, &mut VerifyStats) -> Result<()>,
) -> Result<()> {
    for child in fs::read_dir(dir)? {
        let entry = child?;
        let name = entry.file_name();
        let Some(part) = name.to_str() else { continue };
        if !part
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        {
            continue;
        }
        let hex = format!("{prefix}{part}");
        if prefix.len() < 4 {
            if part.len() == 2 && entry.file_type()?.is_dir() {
                verify_bucket(&entry.path(), algorithm, &hex, stats, inspect)?;
            }
            continue;
        }
        if !entry.file_type()?.is_file() {
            continue;
        }
        let Ok(sri) = Integrity::from_hex(&hex, algorithm) else {
            continue;
        };
        match inspect(&entry.path(), &sri, stats) {
            Err(e) if e.kind() == ErrorKind::NotFound => continue,
            result => result?,
        }
    }
    Ok(())
}
pub(super) fn verify_content(path: &Path, sri: &Integrity, stats: &mut VerifyStats) -> Result<()> {
    let file = fs::File::open(path)?;
    let meta = file.metadata()?;
    verify_reader(path, sri, stats, meta, file)
}
fn verify_reader(
    path: &Path,
    sri: &Integrity,
    stats: &mut VerifyStats,
    meta: fs::Metadata,
    file: impl std::io::Read,
) -> Result<()> {
    match sri.check_stream(file, None) {
        Ok(result) => {
            stats.verified_content += 1;
            stats.kept_size += result.size;
        }
        Err(e) if e.kind() == ErrorKind::InvalidData => {
            // A concurrent writer may have atomically replaced the failed blob.
            let current = path.symlink_metadata()?;
            if current.is_file()
                && current.len() == meta.len()
                && current.modified()? == meta.modified()?
            {
                fs::remove_file(path)?;
                stats.bad_content_count += 1;
                stats.reclaimed_size += meta.len();
            }
        }
        Err(e) => return Err(e),
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn validation_failure() {
        let root = tempfile::tempdir().unwrap();
        crate::put(root.path(), "key", b"content", Default::default()).unwrap();
        let error = scan(root.path(), |_, _, _| {
            Err(std::io::Error::other("stat failed"))
        })
        .unwrap_err();
        assert_eq!(error.to_string(), "stat failed");
    }

    #[test]
    fn stream_failure() {
        struct Failed;
        impl std::io::Read for Failed {
            fn read(&mut self, _: &mut [u8]) -> Result<usize> {
                Err(std::io::Error::other("stream failed"))
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let sri = crate::put(dir.path(), "key", b"data", Default::default()).unwrap();
        let path = crate::content_path(dir.path(), sri.preferred());
        let error = verify_reader(
            &path,
            &sri,
            &mut VerifyStats::default(),
            fs::metadata(&path).unwrap(),
            Failed,
        )
        .unwrap_err();
        assert_eq!(error.to_string(), "stream failed");
        assert!(path.exists());
    }
}

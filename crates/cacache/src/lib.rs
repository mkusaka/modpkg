//! Content-v2 layout from cacache/lib/content/path.js.
mod content {
    pub mod read;
    pub mod write;
}
pub mod entry_index;
pub use entry_index::copy_by_key;
mod get;
pub use get::{
    CacheRead, get, get_by_digest, get_by_digest_with_size, get_with_size, stream,
    stream_by_digest, stream_by_digest_with_size, stream_with_size,
};
pub mod memoization;
mod put;
pub use put::{PutOptions, put, put_stream, write_data};
mod maintenance;
pub mod util;
mod verified;
mod verify;
pub use content::read::{copy, has_content, probe, read, read_with_size, remove_content};
pub use content::write::{write_stream, write_with_stream};
pub use maintenance::{IndexStats, last_run, last_run_date, remove_all, verify_indexed};
use modpkg_ssri::{Hash, Integrity};
use std::{
    fs,
    io::{ErrorKind, Result, Write},
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;
pub use verified::{VerifiedContent, read_verified, read_verified_archive};
pub use verify::{VerifyStats, verify};

/// npm/cacache get.copy.byDigest returns the caller's original key after
/// the verified copy, including metadata options not used for lookup.
pub fn copy_by_digest<'a>(cache: &Path, key: &'a str, dest: &Path) -> Result<&'a str> {
    copy(cache, &Integrity::parse(key)?, dest)?;
    Ok(key)
}

fn content_path(cache: &Path, hash: &Hash) -> PathBuf {
    let hex = hash.hex_digest();
    let mut path = PathBuf::with_capacity(
        cache.as_os_str().len() + "content-v2".len() + hash.algorithm.len() + hex.len() + 5,
    );
    path.push(cache);
    path.push("content-v2");
    path.push(&hash.algorithm);
    path.push(&hex[..2]);
    path.push(&hex[2..4]);
    path.push(&hex[4..]);
    path
}
pub fn write(cache: &Path, sri: &Integrity, data: &[u8]) -> Result<()> {
    publish(cache, sri.check_data(data)?, data)
}

fn publish(cache: &Path, hash: &Hash, data: &[u8]) -> Result<()> {
    publish_with(cache, hash, data, |dir| NamedTempFile::new_in(dir))
}

fn publish_with(
    cache: &Path,
    hash: &Hash,
    data: &[u8],
    stage: impl FnOnce(&Path) -> Result<NamedTempFile>,
) -> Result<()> {
    let path = content_path(cache, hash);
    util::mkdir(cache)?;
    let parent = path.parent().unwrap();
    crate::util::check_parent(cache, &path, true)?;
    // A repeated Windows put can skip the staging write after the
    // caller's SRI check and a complete comparison with the regular file.
    if cfg!(windows)
        && path.symlink_metadata().is_ok_and(|m| m.is_file())
        && matches!(same_content(&path, data), Ok(true))
    {
        return Ok(());
    }
    let mut tmp = stage(parent)?;
    tmp.write_all(data)?;
    // Close the staging handle before publishing. In particular, Windows
    // can deny replacing a target while another writer still has it open.
    // Identical puts need only one publication, including across processes.
    match tmp.into_temp_path().persist_noclobber(&path) {
        Ok(()) => Ok(()),
        Err(e) if publication_conflict(&e.error, &path) => {
            // The caller already verified data against this exact address.
            // Compare bytes before accepting a competing publication.
            if same_content(&path, data)? {
                return Ok(());
            }
            // Preserve bulk writes' ability to repair corrupt cache hits.
            match e.path.persist(&path) {
                Ok(()) => Ok(()),
                Err(e) if publication_conflict(&e.error, &path) && same_content(&path, data)? => {
                    Ok(())
                }
                Err(e) => Err(e.error),
            }
        }
        Err(e) => Err(e.error),
    }
}

fn publication_conflict(error: &std::io::Error, path: &Path) -> bool {
    (error.kind() == ErrorKind::AlreadyExists
        || cfg!(windows) && error.kind() == ErrorKind::PermissionDenied)
        && path.symlink_metadata().is_ok_and(|m| m.is_file())
}

fn same_content(path: &Path, mut data: &[u8]) -> Result<bool> {
    use std::io::Read;
    let mut file = fs::File::open(path)?;
    if file.metadata()?.len() != data.len() as u64 {
        return Ok(false);
    }
    let mut buffer = [0u8; 16384];
    loop {
        let n = file.read(&mut buffer)?;
        if n == 0 {
            return Ok(data.is_empty());
        }
        let Some(rest) = data.strip_prefix(&buffer[..n]) else {
            return Ok(false);
        };
        data = rest;
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(windows)]
    #[test]
    fn identical_put_skips_staging_but_corruption_is_repaired() {
        let dir = tempfile::tempdir().unwrap();
        let cache = dir.path();
        let data = b"abc";
        let digest = modpkg_ssri::from_data(data, "sha256").unwrap();
        let pin = Integrity::parse(&digest.to_string()).unwrap();
        let hash = pin.check_data(data).unwrap();
        write(cache, &pin, data).unwrap();
        publish_with(cache, hash, data, |_| panic!("redundant staging")).unwrap();
        fs::write(content_path(cache, hash), b"bad").unwrap();
        write(cache, &pin, data).unwrap();
        assert_eq!(read(cache, &pin).unwrap(), data);
    }

    // npm/cacache v21.0.1 test/get.js "get.copy with fs.copyfile".
    #[test]
    fn copy_by_digest_returns_the_input_key_after_publication() {
        let dir = tempfile::tempdir().unwrap();
        let cache = dir.path();
        let dest = cache.join("copymehere");
        let data = b"sample";
        let digest = modpkg_ssri::from_data(data, "sha512").unwrap();
        let key = format!("{digest}?extra");
        let pin = Integrity::parse(&key).unwrap();
        write(cache, &pin, data).unwrap();
        assert_eq!(copy_by_digest(cache, &key, &dest).unwrap(), key);
        assert_eq!(fs::read(&dest).unwrap(), data);

        fs::write(content_path(cache, &digest), b"broken").unwrap();
        assert!(copy_by_digest(cache, &key, &dest).is_err());
        assert_eq!(fs::read(&dest).unwrap(), data);
    }

    #[test]
    fn corruption() {
        let d = tempfile::tempdir().unwrap();
        let key = Integrity::parse(
            &modpkg_ssri::from_data(b"abc", "sha256")
                .unwrap()
                .to_string(),
        )
        .unwrap();
        write(d.path(), &key, b"abc").unwrap();
        assert_eq!(read(d.path(), &key).unwrap(), b"abc");
        let file = d.path().join(
            "content-v2/sha256/ba/78/16bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
        );
        fs::write(file, b"bad").unwrap();
        assert_eq!(
            read(d.path(), &key).unwrap_err().kind(),
            ErrorKind::InvalidData
        );
        assert!(write(d.path(), &key, b"bad").is_err());
    }
}

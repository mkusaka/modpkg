//! Content-v2 layout from cacache/lib/content/path.js.
mod content {
    pub mod read;
    pub mod write;
}
pub mod entry_index;
pub mod memoization;
mod put;
pub use put::{PutOptions, put, put_stream, write_data};
pub mod util;
mod verify;
pub use content::read::{copy, has_content, read, read_with_size, remove_content};
pub use content::write::write_stream;
use modpkg_ssri::{Hash, Integrity};
use std::{
    fs,
    io::{ErrorKind, Result, Write},
    path::{Path, PathBuf},
};
pub use verify::{VerifyStats, verify};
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
    let path = content_path(cache, hash);
    util::mkdir(cache)?;
    let parent = path.parent().unwrap();
    crate::util::check_parent(cache, &path, true)?;
    let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
    tmp.write_all(data)?;
    match tmp.persist(&path) {
        Ok(_) => Ok(()),
        Err(e) if e.error.kind() == ErrorKind::AlreadyExists => hash.check_data(&fs::read(path)?),
        Err(e) => Err(e.error),
    }
}
#[cfg(test)]
mod tests {
    use super::*;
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

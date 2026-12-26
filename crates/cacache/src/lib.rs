//! Content-v2 layout from cacache/lib/content/path.js.
use modpkg_ssri::{Hash, Integrity};
use std::{
    fs,
    io::{ErrorKind, Result, Write},
    path::{Path, PathBuf},
};
fn content_path(cache: &Path, hash: &Hash) -> PathBuf {
    let hex = hash
        .digest
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    cache
        .join("content-v2")
        .join(&hash.algorithm)
        .join(&hex[..2])
        .join(&hex[2..4])
        .join(&hex[4..])
}
pub fn read(cache: &Path, sri: &Integrity) -> Result<Vec<u8>> {
    let data = fs::read(content_path(cache, sri.preferred()))?;
    sri.check_data(&data)?;
    Ok(data)
}
pub fn write(cache: &Path, sri: &Integrity, data: &[u8]) -> Result<()> {
    let path = content_path(cache, sri.check_data(data)?);
    let parent = path.parent().unwrap();
    fs::create_dir_all(parent)?;
    let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
    tmp.write_all(data)?;
    match tmp.persist(&path) {
        Ok(_) => Ok(()),
        Err(e) if e.error.kind() == ErrorKind::AlreadyExists => read(cache, sri).map(|_| ()),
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

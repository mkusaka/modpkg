//! cacache/lib/content/read.js. Consider alternate digests only for the chosen algorithm.
use crate::content_path;
use modpkg_ssri::{Hash, Integrity};
use std::{
    fs,
    io::{Error, ErrorKind, Result},
    path::Path,
};

fn with_content_sri<T>(sri: &Integrity, mut find: impl FnMut(&Hash) -> Result<T>) -> Result<T> {
    let mut error = None;
    for hash in sri.candidates() {
        match find(hash) {
            Ok(data) => return Ok(data),
            Err(e) if error.is_none() || e.kind() == ErrorKind::NotFound => error = Some(e),
            Err(_) => {}
        }
    }
    Err(error.expect("parsed integrity has at least one digest"))
}

pub fn has_content(cache: &Path, sri: &Integrity) -> Result<Option<(Hash, u64)>> {
    match with_content_sri(sri, |hash| {
        let meta = fs::metadata(content_path(cache, hash))?;
        Ok((hash.clone(), meta.len()))
    }) {
        Ok(data) => Ok(Some(data)),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

pub fn read(cache: &Path, sri: &Integrity) -> Result<Vec<u8>> {
    read_with_size(cache, sri, None)
}
pub fn read_with_size(cache: &Path, sri: &Integrity, size: Option<u64>) -> Result<Vec<u8>> {
    with_content_sri(sri, |hash| {
        let data = fs::read(content_path(cache, hash))?;
        if let Some(expected) = size
            && expected != data.len() as u64
        {
            return Err(Error::new(
                ErrorKind::InvalidData,
                format!("EBADSIZE: expected {expected} bytes, got {}", data.len()),
            ));
        }
        // Each filename pins a specific digest, including when the caller
        // supplies multiple alternatives for the preferred algorithm.
        hash.check_data(&data)?;
        Ok(data)
    })
}

/// Only publish a destination after verifying the cache object.
pub fn copy(cache: &Path, sri: &Integrity, dest: &Path) -> Result<()> {
    use std::io::Write;
    let bytes = read(cache, sri)?;
    let mut output = tempfile::NamedTempFile::new_in(dest.parent().unwrap_or(Path::new(".")))?;
    output.write_all(&bytes)?;
    output.persist(dest)?;
    Ok(())
}

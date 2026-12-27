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
    copy_with_size(cache, sri, dest, None)
}

pub(crate) fn copy_with_size(
    cache: &Path,
    sri: &Integrity,
    dest: &Path,
    size: Option<u64>,
) -> Result<()> {
    with_content_sri(sri, |hash| {
        let source = fs::File::open(content_path(cache, hash))?;
        let mut output = tempfile::NamedTempFile::new_in(dest.parent().unwrap_or(Path::new(".")))?;
        let mut stream = modpkg_ssri::IntegrityStream::new(&[&hash.algorithm])?;
        stream.copy_to(source, &mut output)?;
        let verified = stream.finish(None, size)?;
        if verified.integrity.preferred() != hash {
            return Err(Error::new(
                ErrorKind::InvalidData,
                "EINTEGRITY: invalid or mismatched digest",
            ));
        }
        output.persist(dest)?;
        Ok(())
    })
}

/// Remove only the selected, digest-addressed content file. An index entry
/// for this digest remains available for independent inspection or repair.
pub fn remove_content(cache: &Path, sri: &Integrity) -> Result<bool> {
    for hash in sri.candidates() {
        let path = content_path(cache, hash);
        if !crate::util::check_parent(cache, &path, false)? {
            continue;
        }
        match fs::remove_file(path) {
            Ok(()) => return Ok(true),
            Err(e) if e.kind() == ErrorKind::NotFound => continue,
            Err(e) => return Err(e),
        }
    }
    Ok(false)
}

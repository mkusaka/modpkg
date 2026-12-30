//! cacache/lib/content/read.js. Consider alternate digests only for the chosen algorithm.
use crate::content_path;
use modpkg_ssri::{Hash, Integrity};
use std::{
    fs,
    io::{Error, ErrorKind, Read, Result},
    path::Path,
};

pub(crate) fn with_content_sri<T>(
    sri: &Integrity,
    mut find: impl FnMut(&Hash) -> Result<T>,
) -> Result<T> {
    let mut error = None;
    let mut tried = 0;
    for hash in sri.candidates() {
        tried += 1;
        match find(hash) {
            Ok(data) => return Ok(data),
            Err(e) if error.is_none() || e.kind() == ErrorKind::NotFound => error = Some(e),
            Err(_) => {}
        }
    }
    let error = error.expect("parsed integrity has at least one digest");
    if tried > 1 && error.kind() == ErrorKind::NotFound {
        return Err(Error::new(
            ErrorKind::NotFound,
            format!("No matching content found for {sri}"),
        ));
    }
    Err(error)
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

const MAX_SINGLE_READ_SIZE: u64 = 64 * 1024 * 1024;

// Never reserve a Vec based on an unbounded stat result. Keep the exact
// file length for the stream and cap the size of each read window.
fn read_window(file: impl Read, remaining: u64) -> std::io::Take<impl Read> {
    file.take(remaining.min(MAX_SINGLE_READ_SIZE))
}
fn read_content(mut file: impl Read, size: u64) -> Result<Vec<u8>> {
    let mut data = Vec::new();
    let mut remaining = size;
    loop {
        let mut chunk = read_window(file.by_ref(), remaining);
        let window = chunk.limit();
        let read = chunk.read_to_end(&mut data)? as u64;
        if read < window || remaining <= window {
            break;
        }
        remaining -= read;
    }
    // Include bytes appended concurrently so a valid prefix cannot mask a
    // corrupt object. Read from the same open file for the entire operation.
    file.read_to_end(&mut data)?;
    Ok(data)
}

pub fn read(cache: &Path, sri: &Integrity) -> Result<Vec<u8>> {
    read_with_size(cache, sri, None)
}
/// npm/cacache lib/content/read.js uses stat for a missing or zero size
/// option. Index records pass their exact size to read_checked instead.
pub fn read_with_size(cache: &Path, sri: &Integrity, size: Option<u64>) -> Result<Vec<u8>> {
    read_checked(cache, sri, size.filter(|&n| n != 0))
}

pub(crate) fn read_checked(cache: &Path, sri: &Integrity, size: Option<u64>) -> Result<Vec<u8>> {
    with_content_sri(sri, |hash| {
        let file = fs::File::open(content_path(cache, hash))?;
        let length = file.metadata()?.len();
        let data = if length > MAX_SINGLE_READ_SIZE {
            read_content(file, length)?
        } else {
            let mut data = Vec::with_capacity(length as usize);
            let mut file = file;
            file.read_to_end(&mut data)?;
            data
        };
        let expected = size.unwrap_or(length);
        if expected != data.len() as u64 {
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

/// npm's optional hasContent probe treats a missing integrity or unexpected
/// stat failure as a miss. Internal verified reads retain strict errors.
pub fn probe(cache: &Path, integrity: &str) -> Result<Option<(Hash, u64)>> {
    if integrity.is_empty() {
        return Ok(None);
    }
    probe_with(&Integrity::parse(integrity)?, |hash| {
        fs::metadata(content_path(cache, hash)).map(|m| m.len())
    })
}
fn probe_with(
    sri: &Integrity,
    mut size: impl FnMut(&Hash) -> Result<u64>,
) -> Result<Option<(Hash, u64)>> {
    match with_content_sri(sri, |h| size(h).map(|n| (h.clone(), n))) {
        Ok(found) => Ok(Some(found)),
        // Node propagates EPERM on Unix, but EACCES is a miss. Rust maps
        // both to PermissionDenied, so distinguish native errors here only.
        Err(e) if cfg!(unix) && e.raw_os_error() == Some(13) => Ok(None),
        Err(e) if !cfg!(windows) && e.kind() == ErrorKind::PermissionDenied => Err(e),
        Err(_) => Ok(None),
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn optional_probe() {
        let d = tempfile::tempdir().unwrap();
        assert!(probe(d.path(), "").unwrap().is_none());
        let hash = |data: &[u8]| modpkg_ssri::from_data(data, "sha1").unwrap().to_string();
        let sri = Integrity::parse(&format!("{} {}", hash(b"a"), hash(b"b"))).unwrap();
        let denied = probe_with(&sri, |_| Err(ErrorKind::PermissionDenied.into()));
        #[cfg(not(windows))]
        assert_eq!(denied.unwrap_err().kind(), ErrorKind::PermissionDenied);
        #[cfg(windows)]
        assert!(denied.unwrap().is_none());
        assert!(
            probe_with(&sri, |_| Err(Error::other("unknown")))
                .unwrap()
                .is_none()
        );
    }
    // npm/cacache v21.0.1 test/content/read.js, "hasContent: permission error"
    // and "hasContent: generic error", with both native permission codes.
    #[cfg(unix)]
    #[test]
    fn optional_probe_distinguishes_access_denied_from_operation_not_permitted() {
        let hash = modpkg_ssri::from_data(b"data", "sha512").unwrap();
        let sri = Integrity::parse(&hash.to_string()).unwrap();
        let probe_error = |code| probe_with(&sri, |_| Err(Error::from_raw_os_error(code)));
        assert_eq!(probe_error(1).unwrap_err().raw_os_error(), Some(1));
        assert!(probe_error(13).unwrap().is_none());
        let denied = || Error::from_raw_os_error(13);
        let err = with_content_sri::<()>(&sri, |_| Err(denied())).unwrap_err();
        assert_eq!(err.raw_os_error(), Some(13));
    }

    // npm/cacache v21.0.1 test/content/read.js, "read: returns only first result
    // if other hashes fails" and "read: unknown error parsing nested integrity data".
    #[test]
    fn alternate_content_uses_first_success_then_missing_then_first_error() {
        let a = modpkg_ssri::from_data(b"foo", "sha512").unwrap();
        let b = modpkg_ssri::from_data(b"bar", "sha512").unwrap();
        let sri = Integrity::parse(&format!("{a} {b}")).unwrap();
        let attempt = |first: Result<u64>, second: Result<u64>| {
            let mut outcomes = [first, second].into_iter();
            with_content_sri(&sri, |_| outcomes.next().unwrap())
        };
        let missing = || Err(Error::new(ErrorKind::NotFound, "one missing"));
        let other = || Err(Error::other("first"));
        assert_eq!(attempt(Ok(1), Ok(2)).unwrap(), 1);
        assert_eq!(attempt(missing(), Ok(2)).unwrap(), 2);
        assert_eq!(attempt(other(), Ok(2)).unwrap(), 2);
        for result in [attempt(other(), missing()), attempt(missing(), other())] {
            let err = result.unwrap_err();
            assert_eq!(err.kind(), ErrorKind::NotFound);
            assert_eq!(
                err.to_string(),
                format!("No matching content found for {sri}")
            );
        }
        let err = attempt(other(), Err(Error::other("second"))).unwrap_err();
        assert_eq!(err.to_string(), "first");
        let one = Integrity::parse(&a.to_string()).unwrap();
        let single = with_content_sri(&one, |_| missing()).unwrap_err();
        assert_eq!(single.to_string(), "one missing");
    }

    #[test]
    fn large_file_window() {
        let size = (1u64 << 53) - 1;
        let reader = std::io::Cursor::new(b"small");
        assert_eq!(read_content(reader, size).unwrap(), b"small");
        assert_eq!(
            read_window(std::io::empty(), size).limit(),
            64 * 1024 * 1024
        );
        assert_eq!(read_window(std::io::empty(), 127).limit(), 127);
        assert_eq!(
            read_content(std::io::Cursor::new(b"longer"), 2).unwrap(),
            b"longer"
        );
    }
}

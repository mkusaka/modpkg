//! Streaming path from cacache/lib/content/write.js.
use crate::content_path;
use modpkg_ssri::{Integrity, IntegrityStream, StreamResult};
use std::{
    fs,
    io::{Error, ErrorKind, Read, Result, Write},
    path::Path,
};

/// Hash while staging the stream. Only a fully verified file can enter content-v2.
pub fn write_stream(
    cache: &Path,
    input: impl Read,
    expected: Option<&Integrity>,
    size: Option<u64>,
) -> Result<StreamResult> {
    let algorithm = expected.map_or("sha512", |s| s.preferred().algorithm.as_str());
    // Like content.write.stream, return the digest of the supplied input.
    // A raw content write never replaces an existing regular object.
    // Indexed writes additionally verify the winner before indexing it.
    stage(
        cache,
        input,
        expected,
        size,
        IntegrityStream::new(&[algorithm])?,
        |_| {},
        false,
    )
}

pub(crate) fn write_stream_observed(
    cache: &Path,
    input: impl Read,
    expected: Option<&Integrity>,
    size: Option<u64>,
    algorithms: &[&str],
    observe: impl FnMut(&[u8]),
) -> Result<StreamResult> {
    let mut requested = if algorithms.is_empty() {
        vec!["sha512"]
    } else {
        algorithms.to_vec()
    };
    if let Some(sri) = expected {
        let algorithm = sri.preferred().algorithm.as_str();
        if !requested.contains(&algorithm) {
            requested.push(algorithm);
        }
    }
    stage(
        cache,
        input,
        expected,
        size,
        IntegrityStream::new(&requested)?,
        observe,
        true,
    )
}

/// Accept a caller-allocated integrity stream and feed it exactly the bytes
/// staged for publication. Never accept precomputed, unverified digests.
pub fn write_with_stream(
    cache: &Path,
    input: impl Read,
    stream: IntegrityStream,
) -> Result<StreamResult> {
    stage(cache, input, None, None, stream, |_| {}, true)
}

fn stage(
    cache: &Path,
    mut input: impl Read,
    expected: Option<&Integrity>,
    size: Option<u64>,
    mut stream: IntegrityStream,
    mut observe: impl FnMut(&[u8]),
    verify_existing: bool,
) -> Result<StreamResult> {
    let temporary = crate::util::staging(cache)?;
    let mut staged = tempfile::NamedTempFile::new_in(&temporary)?;
    let mut buffer = [0u8; 16384];
    loop {
        let n = match input.read(&mut buffer) {
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            res => res?,
        };
        if n == 0 {
            break;
        }
        stream.write_all(&buffer[..n])?;
        staged.write_all(&buffer[..n])?;
        observe(&buffer[..n]);
    }
    let length = staged.as_file().metadata()?.len();
    if length == 0 {
        return Err(Error::new(
            ErrorKind::UnexpectedEof,
            "ENODATA: empty cache stream",
        ));
    }
    let result = stream.finish(expected, size)?;
    if length != result.size {
        return Err(Error::new(
            ErrorKind::InvalidData,
            "EBADSIZE: expected a fresh integrity stream",
        ));
    }
    let path = content_path(cache, result.integrity.preferred());
    crate::util::check_parent(cache, &path, true)?;
    match staged.into_temp_path().persist_noclobber(&path) {
        Ok(_) => {}
        Err(err) if crate::publication_conflict(&err.error, &path) => {
            if !verify_existing {
                return Ok(result);
            }
            // A competing writer must have published verified content.
            result
                .integrity
                .check_stream(fs::File::open(path)?, Some(result.size))?;
        }
        Err(err) => return Err(err.error),
    }
    Ok(result)
}

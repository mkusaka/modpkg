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
    mut input: impl Read,
    expected: Option<&Integrity>,
    size: Option<u64>,
) -> Result<StreamResult> {
    let algorithm = expected.map_or("sha512", |s| &s.preferred().algorithm);
    let mut stream = IntegrityStream::new(&[algorithm])?;
    let temporary = cache.join("tmp");
    fs::create_dir_all(&temporary)?;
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
    }
    if staged.as_file().metadata()?.len() == 0 {
        return Err(Error::new(
            ErrorKind::UnexpectedEof,
            "ENODATA: empty cache stream",
        ));
    }
    let result = stream.finish(expected, size)?;
    let path = content_path(cache, result.integrity.preferred());
    fs::create_dir_all(path.parent().unwrap())?;
    match staged.persist_noclobber(&path) {
        Ok(_) => {}
        Err(err) if err.error.kind() == ErrorKind::AlreadyExists => {
            // A competing writer must have published verified content.
            result
                .integrity
                .check_stream(fs::File::open(path)?, Some(result.size))?;
        }
        Err(err) => return Err(err.error),
    }
    Ok(result)
}

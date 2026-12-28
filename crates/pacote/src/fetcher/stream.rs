//! Retry the stream handler as in pacote/lib/fetcher.js. All reads and
//! cleanup are scoped by the caller. The dispatcher does no I/O itself.
use serde_json::{Value, json};
use std::io;
use std::time::Instant;

#[derive(Debug)]
pub enum TarballError {
    Integrity(io::Error),
    GzipHeader(io::Error),
    /// The tar parser and the integrity stream may report separate errors.
    /// An unrecognized archive on its own is never a reason to retry.
    BadArchive {
        archive: io::Error,
        checksum: Option<crate::file::FileFetchError>,
    },
    Io(io::Error),
}

impl TarballError {
    fn retry(self, log: &mut impl FnMut(Value)) -> io::Result<(io::Error, bool)> {
        match self {
            Self::Integrity(error) => Ok((error, true)),
            Self::GzipHeader(error) => {
                let message = "zlib: incorrect header check";
                log(json!(["warn", "tar", message]));
                log(json!(["silly", "tar", {
                    "message": message,
                    "errno": -3,
                    "code": "Z_DATA_ERROR",
                    "recoverable": false,
                    "tarCode": "TAR_ABORT"
                }]));
                Ok((error, true))
            }
            Self::BadArchive { archive, checksum } => {
                let message = "TAR_BAD_ARCHIVE: Unrecognized archive format";
                log(json!(["warn", "tar", message]));
                log(json!(["silly", "tar", {
                    "message": message,
                    "tarCode": "TAR_BAD_ARCHIVE",
                    "cause": archive.to_string()
                }]));
                match checksum.filter(|error| error.checksum.is_some()) {
                    Some(error) => Ok((io::Error::other(error), true)),
                    None => Err(archive),
                }
            }
            Self::Io(error) => match error.kind() {
                io::ErrorKind::NotFound | io::ErrorKind::IsADirectory => Ok((error, false)),
                _ => Err(error),
            },
        }
    }
}

/// Handle a resolved, integrity-pinned stream. A cache lookup precedes
/// stream consumption, so pacote's HTTP log records the lookup even when
/// the stream later fails. Each handler must validate its own input before
/// returning success. No callback or diagnostic changes source permissions.
pub fn tarball_stream<T>(
    spec: &str,
    integrity: &str,
    cached: impl FnOnce() -> Result<T, TarballError>,
    mut source: impl FnMut() -> Result<T, TarballError>,
    mut cleanup: impl FnMut() -> io::Result<()>,
    mut log: impl FnMut(Value),
) -> io::Result<T> {
    let start = Instant::now();
    let result = cached();
    let elapsed = start.elapsed().as_millis();
    log(json!([
        "http",
        "cache",
        format!("{spec} {elapsed}ms (cache hit)")
    ]));
    let error = match result {
        Ok(value) => return Ok(value),
        Err(error) => error,
    };
    let (_, corrupt) = error.retry(&mut log)?;
    let id = format!("{spec} ({integrity})");
    if corrupt {
        let message = format!("cached data for {id} seems to be corrupted. Refreshing cache.");
        log(json!(["warn", "tarball", message]));
        cleanup()?;
    }
    let message = format!("no local data for {spec}. Extracting by manifest.");
    log(json!(["silly", "tarball", message]));

    let mut retried = false;
    loop {
        let error = match source() {
            Ok(value) => return Ok(value),
            Err(error) => error,
        };
        let (reason, _) = error.retry(&mut log)?;
        let message = format!("tarball data for {id} seems to be corrupted. Trying again.");
        log(json!(["warn", "tarball", message]));
        cleanup()?;
        if retried {
            return Err(reason);
        }
        retried = true;
    }
}

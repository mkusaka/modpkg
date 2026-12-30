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

fn cache_miss(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::NotFound | io::ErrorKind::IsADirectory
    )
}

impl TarballError {
    fn gzip(error: io::Error, log: &mut impl FnMut(Value)) -> io::Result<(io::Error, bool)> {
        let (code, errno, message) = match crate::archive_error_code(&error) {
            "Z_BUF_ERROR" => ("Z_BUF_ERROR", -5, "zlib: unexpected end of file".to_owned()),
            "Z_DATA_ERROR" => ("Z_DATA_ERROR", -3, format!("zlib: {error}")),
            // Older handlers identify an invalid gzip header themselves.
            _ => (
                "Z_DATA_ERROR",
                -3,
                "zlib: incorrect header check".to_owned(),
            ),
        };
        log(json!(["warn", "tar", message]));
        log(json!(["silly", "tar", {
            "message": message,
            "errno": errno,
            "code": code,
            "recoverable": false,
            "tarCode": "TAR_ABORT"
        }]));
        if code == "Z_DATA_ERROR" {
            Ok((error, true))
        } else {
            Err(error)
        }
    }

    fn retry(self, log: &mut impl FnMut(Value)) -> io::Result<(io::Error, bool)> {
        // Classify native failures by their type, never by text supplied
        // by a stream handler or by the filesystem.
        let native_tar = |e: &io::Error| e.get_ref().is_some_and(|v| v.is::<crate::TarFailure>());
        let integrity = |error: &crate::file::FileFetchError| matches!(&error.checksum, Some(c) if c.code == "EINTEGRITY");
        let checksum = |error: &io::Error| {
            error
                .get_ref()
                .and_then(|e| e.downcast_ref::<crate::file::FileFetchError>())
                .map(integrity)
        };
        let failure = match self {
            // A checked file handler may wrap every error as Integrity.
            // Prefer the actual diagnostic over this generic category.
            Self::Integrity(error) if checksum(&error) == Some(false) => return Err(error),
            Self::Io(error) if checksum(&error) == Some(true) => Self::Integrity(error),
            Self::Io(archive) if native_tar(&archive) => Self::BadArchive {
                archive,
                checksum: None,
            },
            other => other,
        };
        match failure {
            Self::Integrity(error) => Ok((error, true)),
            Self::GzipHeader(error) => Self::gzip(error, log),
            Self::Io(error) if crate::archive_error_code(&error) != "ETAR" => {
                Self::gzip(error, log)
            }
            Self::BadArchive { archive, checksum } => {
                let message = archive
                    .get_ref()
                    .and_then(|e| e.downcast_ref::<crate::TarFailure>())
                    .unwrap_or(&crate::TarFailure::Unrecognized)
                    .diagnostic();
                log(json!(["warn", "tar", message]));
                log(json!(["silly", "tar", {
                    "message": message,
                    "code": "TAR_BAD_ARCHIVE",
                    "recoverable": false,
                    "tarCode": "TAR_BAD_ARCHIVE",
                    "cause": archive.to_string()
                }]));
                match checksum.filter(integrity) {
                    Some(error) => Ok((io::Error::other(error), true)),
                    None => Err(archive),
                }
            }
            Self::Io(error) if cache_miss(&error) => Ok((error, false)),
            Self::Io(error) => Err(error),
        }
    }
}

/// Handle a resolved stream. With an integrity pin a cache lookup precedes
/// stream consumption, so pacote's HTTP log records the lookup even when
/// the stream later fails. Each handler must validate its own input before
/// returning success. No callback or diagnostic changes source permissions.
pub fn tarball_stream<T>(
    spec: &str,
    integrity: &str,
    cached: impl FnOnce() -> Result<T, TarballError>,
    source: impl FnMut() -> Result<T, TarballError>,
    cleanup: impl FnMut() -> io::Result<()>,
    log: impl FnMut(Value),
) -> io::Result<T> {
    tarball_stream_with_preference(spec, integrity, false, cached, source, cleanup, log)
}

/// A resolved source with preferOnline or no integrity pin starts at
/// fromResolved without calling the digest cache or logging a miss.
/// The source callback remains responsible for offline and origin policy.
pub fn tarball_stream_with_preference<T>(
    spec: &str,
    integrity: &str,
    prefer_online: bool,
    cached: impl FnOnce() -> Result<T, TarballError>,
    mut source: impl FnMut() -> Result<T, TarballError>,
    mut cleanup: impl FnMut() -> io::Result<()>,
    mut log: impl FnMut(Value),
) -> io::Result<T> {
    if !prefer_online && !integrity.is_empty() {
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
        if corrupt {
            let id = format!("{spec} ({integrity})");
            let message = format!("cached data for {id} seems to be corrupted. Refreshing cache.");
            log(json!(["warn", "tarball", message]));
            // A rejected cache cleanup reaches fromResolved just like a
            // failed cache read. Cleanup inside the source retry stays terminal.
            if let Err(error) = cleanup()
                && !cache_miss(&error)
            {
                return Err(error);
            }
        }
        let message = format!("no local data for {spec}. Extracting by manifest.");
        log(json!(["silly", "tarball", message]));
    }

    let pin = if integrity.is_empty() {
        "null"
    } else {
        integrity
    };
    let id = format!("{spec} ({pin})");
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

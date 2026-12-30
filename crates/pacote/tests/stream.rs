//! Ported from pacote/test/fetcher.js, parent suite "extract".
use flate2::read::MultiGzDecoder;
use modpkg_pacote::fetcher::{TarballError, tarball_stream};
use modpkg_pacote::file::{FileFetcher, FileOptions};
use serde_json::{Value, json};
use std::io::{self, ErrorKind};

const ARCHIVE: &[u8] = include_bytes!("fixtures/abbrev-1.1.1.tgz");
const SRI: &str = "sha512-nne9/IiQ/hzIhY6pdDnbBtz7DjPTKrY00P/zvPSm5pOFkl6xuGrGnXn/VtTNNfNtAfZ9/1RtehkszU9qcTii0Q==";

fn check_hit(log: &Value, spec: &str) {
    assert_eq!(log[0], "http");
    assert_eq!(log[1], "cache");
    let elapsed = log[2]
        .as_str()
        .unwrap()
        .strip_prefix(spec)
        .unwrap()
        .trim_start()
        .strip_suffix("ms (cache hit)")
        .unwrap();
    assert!(elapsed.parse::<u128>().is_ok());
}

// pacote v22.0.1 test/fetcher.js "extract" cached and uncached cases,
// extended to the preferOnline branch in lib/fetcher.js tarballStream.
#[test]
fn only_pinned_streams_without_prefer_online_consult_the_digest_cache() {
    use modpkg_pacote::fetcher::tarball_stream_with_preference;
    for prefer_online in [false, true] {
        for pin in ["", SRI] {
            let mut logs = Vec::new();
            let result = tarball_stream_with_preference(
                "sample",
                pin,
                prefer_online,
                || Ok("cache"),
                || Ok("source"),
                || panic!("successful reads need no cleanup"),
                |log| logs.push(log),
            )
            .unwrap();
            if !prefer_online && !pin.is_empty() {
                assert_eq!(result, "cache");
                assert_eq!(logs.len(), 1);
                check_hit(&logs[0], "sample");
            } else {
                assert_eq!(result, "source");
                assert!(logs.is_empty());
            }
        }
    }
}

// pacote v22.0.1 lib/fetcher.js fromResolved retries a missing stream
// once even without a pin. There is no cache-hit or cache-miss message.
#[test]
fn unpinned_source_retry_logs_only_the_source_failure() {
    let mut logs = Vec::new();
    let mut reads = 0;
    let mut cleanups = 0;
    let result = tarball_stream(
        "sample",
        "",
        || panic!("no digest to look up"),
        || {
            reads += 1;
            if reads == 1 {
                Err(TarballError::Io(ErrorKind::NotFound.into()))
            } else {
                Ok("source")
            }
        },
        || {
            cleanups += 1;
            Ok(())
        },
        |log| logs.push(log),
    )
    .unwrap();
    assert_eq!(result, "source");
    assert_eq!((reads, cleanups), (2, 1));
    assert_eq!(
        logs,
        [json!([
            "warn",
            "tarball",
            "tarball data for sample (null) seems to be corrupted. Trying again."
        ])]
    );
}

#[test]
fn refresh_corrupt_stream() {
    for spec in [
        "file:test/fixtures/abbrev-1.1.1.tgz",
        r"file:test\fixtures\abbrev-1.1.1.tgz",
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let name = "abbrev-1.1.1.tgz";
        std::fs::write(root.join(name), ARCHIVE).unwrap();
        let cache = root.join("cache");
        let bad = root.join("bad-stream");
        let mut bytes = ARCHIVE.to_vec();
        bytes.extend_from_slice(b"wrong content, not even a tarball");
        std::fs::write(&bad, bytes).unwrap();
        let options = FileOptions {
            integrity: Some(SRI),
            ..Default::default()
        };
        let mut logs = Vec::new();
        let file = tarball_stream(
            spec,
            SRI,
            || -> Result<FileFetcher, TarballError> {
                let stream = std::fs::File::open(&bad).map_err(TarballError::Io)?;
                let mut decoder = MultiGzDecoder::new(stream);
                io::copy(&mut decoder, &mut io::sink()).map_err(TarballError::GzipHeader)?;
                panic!("unexpected success decoding the second gzip member");
            },
            || {
                assert!(!bad.exists());
                FileFetcher::open_checked(root, name, &cache, &options)
                    .map_err(|e| TarballError::Io(io::Error::other(e)))
            },
            || std::fs::remove_file(&bad),
            |log| logs.push(log),
        )
        .unwrap();
        let dest = root.join("badcache");
        std::fs::create_dir(&dest).unwrap();
        let info = file.extract(&dest).unwrap();
        assert_eq!(info["integrity"], SRI);
        let resolved = root.join(name).canonicalize().unwrap();
        assert_eq!(info["resolved"], json!(resolved));
        let bytes = std::fs::read(dest.join("package.json")).unwrap();
        let pkg: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(pkg["name"], "abbrev");
        assert_eq!(pkg["version"], "1.1.1");
        assert_eq!(logs.len(), 5);
        check_hit(&logs[0], spec);
        let message = "zlib: incorrect header check";
        assert_eq!(logs[1], json!(["warn", "tar", message]));
        assert_eq!(
            logs[2],
            json!(["silly", "tar", {
                "message": message,
                "errno": -3,
                "code": "Z_DATA_ERROR",
                "recoverable": false,
                "tarCode": "TAR_ABORT"
            }])
        );
        let id = format!("{spec} ({SRI})");
        let warning = format!("cached data for {id} seems to be corrupted. Refreshing cache.");
        let refresh = format!("no local data for {spec}. Extracting by manifest.");
        assert_eq!(logs[3], json!(["warn", "tarball", warning]));
        assert_eq!(logs[4], json!(["silly", "tarball", refresh]));
    }
}

// npm/pacote v22.0.1 test/fetcher.js "extract" and lib/fetcher.js
// isDataCorruptionError: only Z_DATA_ERROR triggers a cache refresh.
#[test]
fn typed_decoder_errors_keep_their_message_and_retry_policy() {
    let mut damaged = ARCHIVE.to_vec();
    let size = damaged.len();
    damaged[size - 8] ^= 1;
    for (bytes, code, reason, errno, retries) in [
        (
            damaged.as_slice(),
            "Z_DATA_ERROR",
            "incorrect data check",
            -3,
            1,
        ),
        (
            &ARCHIVE[..size - 1],
            "Z_BUF_ERROR",
            "unexpected end of file",
            -5,
            0,
        ),
    ] {
        let mut logs = Vec::new();
        let mut cleanups = 0;
        let mut calls = 0;
        let dest = tempfile::tempdir().unwrap();
        let result = tarball_stream(
            "file:sample.tgz",
            SRI,
            || modpkg_pacote::extract(bytes, dest.path()).map_err(TarballError::Io),
            || {
                calls += 1;
                Ok(())
            },
            || {
                cleanups += 1;
                Ok(())
            },
            |log| logs.push(log),
        );
        assert_eq!(calls, retries);
        assert_eq!(cleanups, retries);
        assert_eq!(result.is_ok(), retries == 1);
        assert_eq!(logs[1], json!(["warn", "tar", format!("zlib: {reason}")]));
        assert_eq!(logs[2][2]["code"], code);
        assert_eq!(logs[2][2]["errno"], errno);
        assert_eq!(logs[2][2]["tarCode"], "TAR_ABORT");
    }
}

#[test]
fn retry_integrity_once() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let name = "abbrev-1.1.1.tgz";
    std::fs::write(root.join(name), ARCHIVE).unwrap();
    let cache = root.join("cache");
    let options = FileOptions {
        integrity: Some("sha512-0"),
        ..Default::default()
    };
    let spec = "file:test/fixtures/abbrev-1.1.1.tgz";
    let mut logs = Vec::new();
    let mut reads = 0;
    let mut cleanups = 0;
    let result = tarball_stream(
        spec,
        "sha512-0",
        || Err(TarballError::Io(ErrorKind::NotFound.into())),
        || {
            reads += 1;
            FileFetcher::open_checked(root, name, &cache, &options).map_err(|error| {
                assert_eq!(error.checksum.as_ref().unwrap().code, "EINTEGRITY");
                TarballError::Integrity(io::Error::other(error))
            })
        },
        || {
            cleanups += 1;
            Ok(())
        },
        |log| logs.push(log),
    );
    let Err(error) = result else {
        panic!("invalid integrity accepted");
    };
    assert!(error.to_string().starts_with("EINTEGRITY"));
    assert_eq!(reads, 2);
    assert_eq!(cleanups, 2);
    assert!(!cache.exists());
    assert_eq!(logs.len(), 4);
    check_hit(&logs[0], spec);
    let refresh = format!("no local data for {spec}. Extracting by manifest.");
    let id = format!("{spec} (sha512-0)");
    let warning = format!("tarball data for {id} seems to be corrupted. Trying again.");
    assert_eq!(logs[1], json!(["silly", "tarball", refresh]));
    assert_eq!(logs[2], json!(["warn", "tarball", warning]));
    assert_eq!(logs[3], logs[2]);
}

// npm/pacote v22.0.1 test/fetcher.js "extract": cached EINTEGRITY
// refreshes once. A handler's similarly worded I/O error does not.
#[test]
fn checked_file_errors_keep_integrity_classification_through_io() {
    let dir = tempfile::tempdir().unwrap();
    let cache = dir.path().join("cache");
    std::fs::write(dir.path().join("pkg.tgz"), ARCHIVE).unwrap();
    let options = FileOptions {
        integrity: Some("sha512-0"),
        ..Default::default()
    };
    let error = FileFetcher::open_checked(dir.path(), "pkg.tgz", &cache, &options)
        .err()
        .unwrap();
    let text = error.to_string();
    let typed = io::Error::other(error);
    let plain = io::Error::other(text.clone());
    for (cause, refresh) in [(typed, true), (plain, false)] {
        let mut cleaned = false;
        let result = tarball_stream(
            "file:pkg.tgz",
            "sha512-0",
            || Err(TarballError::Io(cause)),
            || Ok("retried"),
            || {
                cleaned = true;
                Ok(())
            },
            |_| {},
        );
        assert_eq!(cleaned, refresh);
        if refresh {
            assert_eq!(result.unwrap(), "retried");
        } else {
            assert_eq!(result.unwrap_err().to_string(), text);
        }
    }
}

// npm/pacote v22.0.1 lib/fetcher.js isDataCorruptionError and
// test/fetcher.js "a non-retriable cache error". A handler can attach
// size diagnostics to the tar error without reporting EINTEGRITY.
#[test]
fn bad_archive_with_size_diagnostics_does_not_refresh_the_cache() {
    let dir = tempfile::tempdir().unwrap();
    let cache = dir.path().join("cache");
    std::fs::write(dir.path().join("pkg.tgz"), ARCHIVE).unwrap();
    let options = FileOptions {
        integrity: Some("sha512-0"),
        ..Default::default()
    };
    let mut detail = FileFetcher::open_checked(dir.path(), "pkg.tgz", &cache, &options)
        .err()
        .unwrap();
    detail.checksum.as_mut().unwrap().code = "EBADSIZE";
    let mut logs = Vec::new();
    let err = tarball_stream::<()>(
        "file:pkg.tgz",
        SRI,
        || {
            Err(TarballError::BadArchive {
                archive: io::Error::new(ErrorKind::InvalidData, "invalid archive"),
                checksum: Some(detail),
            })
        },
        || panic!("unexpected source read"),
        || panic!("unexpected cleanup"),
        |log| logs.push(log),
    )
    .unwrap_err();
    assert_eq!(err.to_string(), "invalid archive");
    assert_eq!(logs.len(), 3);
    assert_eq!(logs[2][2]["code"], "TAR_BAD_ARCHIVE");
}

// npm/pacote v22.0.1 test/fetcher.js "a non-retriable cache error".
// An explicit wrapper cannot promote EBADSIZE or a file error with no
// checksum diagnosis into EINTEGRITY.
#[test]
fn checked_file_error_codes_take_precedence_over_the_stream_category() {
    let dir = tempfile::tempdir().unwrap();
    let cache = dir.path().join("cache");
    std::fs::write(dir.path().join("pkg.tgz"), ARCHIVE).unwrap();
    let options = FileOptions {
        integrity: Some("sha512-0"),
        ..Default::default()
    };
    for size_error in [true, false] {
        let mut detail = FileFetcher::open_checked(dir.path(), "pkg.tgz", &cache, &options)
            .err()
            .unwrap();
        if size_error {
            detail.checksum.as_mut().unwrap().code = "EBADSIZE";
        } else {
            detail.checksum = None;
        }
        let mut logs = Vec::new();
        let error = tarball_stream::<()>(
            "file:pkg.tgz",
            SRI,
            || Err(TarballError::Integrity(io::Error::other(detail))),
            || panic!("unexpected source read"),
            || panic!("unexpected cleanup"),
            |log| logs.push(log),
        )
        .unwrap_err();
        let detail = error
            .get_ref()
            .unwrap()
            .downcast_ref::<modpkg_pacote::file::FileFetchError>()
            .unwrap();
        assert_eq!(detail.checksum.is_some(), size_error);
        assert_eq!(logs.len(), 1);
        check_hit(&logs[0], "file:pkg.tgz");
    }
}

// npm/pacote v22.0.1 lib/fetcher.js tarballStream fromCache.catch(fromResolved)
// and test/fetcher.js "a non-retriable cache error".
#[test]
fn missing_cache_during_cleanup_is_retriable_only_before_the_source_read() {
    for kind in [
        ErrorKind::NotFound,
        ErrorKind::IsADirectory,
        ErrorKind::PermissionDenied,
    ] {
        for at_source in [false, true] {
            let corrupt = || TarballError::Integrity(io::Error::other("mismatch"));
            let mut calls = 0;
            let mut cleanups = 0;
            let result = tarball_stream(
                "file:sample.tgz",
                SRI,
                || {
                    if at_source {
                        Err(TarballError::Io(ErrorKind::NotFound.into()))
                    } else {
                        Err(corrupt())
                    }
                },
                || {
                    calls += 1;
                    if at_source { Err(corrupt()) } else { Ok(()) }
                },
                || {
                    cleanups += 1;
                    Err(kind.into())
                },
                |_| {},
            );
            assert_eq!(cleanups, 1);
            if at_source || kind == ErrorKind::PermissionDenied {
                assert_eq!(result.unwrap_err().kind(), kind);
                assert_eq!(calls, usize::from(at_source));
            } else {
                result.unwrap();
                assert_eq!(calls, 1);
            }
        }
    }
}

#[test]
fn permission_denied_is_terminal() {
    let error = tarball_stream::<()>(
        "file:example.tgz",
        SRI,
        || Err(TarballError::Io(ErrorKind::PermissionDenied.into())),
        || panic!("unexpected source read"),
        || panic!("unexpected cleanup"),
        |_| {},
    )
    .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::PermissionDenied);
}

fn malformed_header(bytes: &[u8]) -> io::Error {
    let mut archive = tar::Archive::new(bytes);
    let mut entries = archive.entries().unwrap();
    let Some(Err(error)) = entries.next() else {
        panic!("expected tar header rejection");
    };
    error
}

#[test]
fn windows_cache_archive_and_integrity_errors() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let name = "abbrev-1.1.1.tgz";
    std::fs::write(root.join(name), ARCHIVE).unwrap();
    let cache = root.join("cache");
    let bad = root.join("cached.tar");
    let bytes = [b'x'; 512];
    std::fs::write(&bad, bytes).unwrap();
    let options = FileOptions {
        integrity: Some("sha512-0"),
        ..Default::default()
    };
    let spec = r"file:test\fixtures\abbrev-1.1.1.tgz";
    let mut logs = Vec::new();
    let result = tarball_stream(
        spec,
        "sha512-0",
        || {
            let archive = malformed_header(&std::fs::read(&bad).unwrap());
            let checked = FileFetcher::open_checked(root, "cached.tar", &cache, &options);
            Err(TarballError::BadArchive {
                archive,
                checksum: checked.err(),
            })
        },
        || {
            assert!(!bad.exists());
            FileFetcher::open_checked(root, name, &cache, &options)
                .map_err(|e| TarballError::Integrity(io::Error::other(e)))
        },
        || {
            if bad.exists() {
                std::fs::remove_file(&bad)?;
            }
            Ok(())
        },
        |log| logs.push(log),
    );
    let Err(error) = result else {
        panic!("invalid integrity accepted");
    };
    let cause = error.get_ref().unwrap();
    let failure = cause.downcast_ref::<modpkg_pacote::file::FileFetchError>();
    let detail = failure.unwrap().checksum.as_ref().unwrap();
    assert_eq!(detail.code, "EINTEGRITY");
    assert_eq!(detail.size, ARCHIVE.len());
    assert_eq!(detail.found["sha512"][0]["source"], SRI);
    assert!(!cache.exists());
    check_hit(&logs[0], spec);
    let message = "TAR_BAD_ARCHIVE: Unrecognized archive format";
    assert_eq!(logs[1], json!(["warn", "tar", message]));
    assert_eq!(logs[2][0], "silly");
    assert_eq!(logs[2][1], "tar");
    assert_eq!(logs[2][2]["cause"], malformed_header(&bytes).to_string());
    let id = format!("{spec} (sha512-0)");
    let warning = format!("cached data for {id} seems to be corrupted. Refreshing cache.");
    let refresh = format!("no local data for {spec}. Extracting by manifest.");
    assert_eq!(logs[3], json!(["warn", "tarball", warning]));
    assert_eq!(logs[4], json!(["silly", "tarball", refresh]));
}

// npm/cli 7acc3775 node-tar parse.js MAYBEEND and npm/pacote v22.0.1
// test/fetcher.js "extract": a short tar body alone is not retryable.
#[test]
fn short_member_logs_block_counts_without_retrying_the_stream() {
    let mut header = tar::Header::new_ustar();
    header.set_path("package/item").unwrap();
    header.set_size(1025);
    header.set_mode(0o644);
    header.set_cksum();
    let mut data = header.as_bytes().to_vec();
    data.extend([0; 16]);
    let dir = tempfile::tempdir().unwrap();
    let archive = modpkg_pacote::extract(&data, dir.path()).unwrap_err();
    let mut logs = Vec::new();
    let err = tarball_stream::<()>(
        "file:sample.tar",
        SRI,
        || {
            Err(TarballError::BadArchive {
                archive,
                checksum: None,
            })
        },
        || panic!("unexpected source read"),
        || panic!("unexpected cleanup"),
        |log| logs.push(log),
    )
    .unwrap_err();
    let reason = "Truncated input (needed 1536 more bytes, only 16 available)";
    let message = format!("TAR_BAD_ARCHIVE: {reason}");
    assert_eq!(err.to_string(), reason);
    assert_eq!(logs[1], json!(["warn", "tar", message]));
    assert_eq!(logs[2][2]["message"], message);
    assert_eq!(logs[2][2]["code"], "TAR_BAD_ARCHIVE");
    assert_eq!(logs[2][2]["recoverable"], false);
    assert_eq!(logs[2][2]["tarCode"], "TAR_BAD_ARCHIVE");
}

// npm/pacote v22.0.1 test/fetcher.js "extract": report TAR_BAD_ARCHIVE
// only for a failure produced by the parser itself.
#[test]
fn io_handlers_distinguish_invalid_tar_from_identical_error_text() {
    let dir = tempfile::tempdir().unwrap();
    let tar = modpkg_pacote::extract(b"not a package", dir.path()).unwrap_err();
    let other = io::Error::new(tar.kind(), tar.to_string());
    for (error, reported) in [(tar, true), (other, false)] {
        let mut logs = Vec::new();
        let err = tarball_stream::<()>(
            "file:sample.tar",
            SRI,
            || Err(TarballError::Io(error)),
            || panic!("unexpected source read"),
            || panic!("unexpected cleanup"),
            |log| logs.push(log),
        )
        .unwrap_err();
        assert_eq!(err.to_string(), "unrecognized archive");
        check_hit(&logs[0], "file:sample.tar");
        if reported {
            assert_eq!(logs[2][2]["code"], "TAR_BAD_ARCHIVE");
            assert_eq!(logs[2][2]["recoverable"], false);
            assert_eq!(logs[2][2]["tarCode"], "TAR_BAD_ARCHIVE");
        } else {
            assert_eq!(logs.len(), 1);
        }
    }
}

#[test]
fn malformed_archive_alone_is_terminal() {
    let archive = malformed_header(&[b'x'; 512]);
    let message = archive.to_string();
    let error = tarball_stream::<()>(
        "file:example.tar",
        SRI,
        || {
            Err(TarballError::BadArchive {
                archive,
                checksum: None,
            })
        },
        || panic!("unexpected source read"),
        || panic!("unexpected cleanup"),
        |_| {},
    )
    .unwrap_err();
    assert_eq!(error.to_string(), message);
}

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

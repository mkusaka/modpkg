//! Negative cases from tools/tarball-parity.py, using only local archives.
use serde_json::{Value, json};
use std::{fs, process::Command};

fn reject(data: &[u8], expected: &str, code: i32) -> Value {
    let summary = "TAR_BAD_ARCHIVE: Unrecognized archive format";
    reject_with_summary(data, expected, code, summary)
}

fn reject_with_summary(data: &[u8], expected: &str, code: i32, summary: &str) -> Value {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let app = json!({"name":"app","version":"1.0.0","dependencies":{"sample":"file:sample.tgz"}});
    let integrity = modpkg_ssri::from_data(data, "sha512").unwrap().to_string();
    let lock = json!({
        "name":"app","version":"1.0.0","lockfileVersion":3,"requires":true,
        "packages":{"":app,"node_modules/sample":{
            "version":"1.0.0","resolved":"file:sample.tgz","integrity":integrity
        }}
    })
    .to_string();
    fs::write(root.join("package.json"), app.to_string()).unwrap();
    fs::write(root.join("package-lock.json"), &lock).unwrap();
    fs::write(root.join("sample.tgz"), data).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .env("HOME", root)
        .env("USERPROFILE", root)
        .env("npm_config_cache", root.join("cache"))
        .args([
            "ci",
            "--offline",
            "--ignore-scripts",
            "--no-fund",
            "--no-audit",
            "--json",
        ])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(code), "{out:?}");
    let report: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["error"]["code"], expected, "{report}");
    if expected == "TAR_BAD_ARCHIVE" {
        assert_eq!(report["error"]["summary"], summary);
        assert_eq!(report["error"]["detail"], "");
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(stderr.contains("mod error code TAR_BAD_ARCHIVE"));
        assert!(stderr.contains(&format!("mod error {summary}")));
    }
    if expected == "Z_BUF_ERROR" {
        assert_eq!(report["error"]["summary"], "zlib: unexpected end of file");
        assert_eq!(report["error"]["detail"], "unexpected end of file");
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(stderr.contains("mod error errno -5"));
        assert!(stderr.contains("mod error cause unexpected end of file"));
    }
    assert!(!root.join("node_modules/sample").exists());
    let public = fs::read_to_string(root.join("package-lock.json")).unwrap();
    assert_eq!(public, lock);
    report
}

#[test]
fn unrecognized_tarball_reports_node_tar_error() {
    reject(&b"not a package archive".repeat(40), "TAR_BAD_ARCHIVE", 1);
}

#[test]
fn corrupt_gzip_exits_with_zlib_data_error() {
    let mut payload = [0u8; 23];
    payload[..3].copy_from_slice(&[0x1f, 0x8b, 8]);
    let code = if cfg!(windows) { -3 } else { 253 };
    let stored = (0, "invalid stored block lengths");
    let reserved = (7, "invalid block type");
    let dynamic = (245, "too many length or distance symbols");
    for (first, cause) in [stored, reserved, dynamic] {
        payload[10] = first;
        let report = reject(&payload, "Z_DATA_ERROR", code);
        assert_eq!(report["error"]["detail"], cause);
        assert_eq!(report["error"]["summary"], format!("zlib: {cause}"));
    }
}

#[test]
fn reserved_fixed_symbols_preserve_zlib_diagnostics() {
    let code = if cfg!(windows) { -3 } else { 253 };
    let mut payload = [31, 139, 8, 0, 0, 0, 0, 0, 0, 255, 27, 0];
    for suffix in [3, 7] {
        payload[11] = suffix;
        let report = reject(&payload, "Z_DATA_ERROR", code);
        let cause = "invalid literal/length code";
        assert_eq!(report["error"]["detail"], cause);
        assert_eq!(report["error"]["summary"], format!("zlib: {cause}"));
    }
    let code = if cfg!(windows) { -5 } else { 251 };
    reject(&payload[..11], "Z_BUF_ERROR", code);
}

// npm/cli 7acc3775 ci with a local archive. Keep the zlib diagnostic and
// exit status even when decoding stops before the first tar record.
#[test]
fn malformed_deflate_tables_and_distances_preserve_zlib_diagnostics() {
    let code = if cfg!(windows) { -3 } else { 253 };
    let header = [31, 139, 8, 0, 0, 0, 0, 0, 0, 255];
    for (body, cause) in [
        (&[3, 62][..], "invalid distance code"),
        (&[3, 126], "invalid distance code"),
        (&[5, 0, 18, 0], "invalid bit length repeat"),
        (&[5, 32, 18, 0, 0], "invalid bit length repeat"),
        (&[5, 0, 2, 0], "invalid code lengths set"),
        (&[5, 0, 146, 0], "invalid code lengths set"),
        (&[3, 2], "invalid distance too far back"),
        (&[3, 94, 0, 0], "invalid distance too far back"),
    ] {
        let payload = [header.as_slice(), body].concat();
        let report = reject(&payload, "Z_DATA_ERROR", code);
        assert_eq!(report["error"]["detail"], cause);
        assert_eq!(report["error"]["summary"], format!("zlib: {cause}"));
    }
    let code = if cfg!(windows) { -5 } else { 251 };
    for tail in [[3, 94, 0], [5, 0, 2], [5, 0, 146], [5, 0, 18]] {
        let payload = [header.as_slice(), &tail].concat();
        reject(&payload, "Z_BUF_ERROR", code);
    }
}

// npm/cli 7acc3775 node-tar and minizlib. An empty alphabet initially
// looks incomplete, then fails when zlib can inspect the final symbol.
#[test]
fn empty_code_lengths_require_a_complete_block_before_reporting_a_missing_end() {
    let mut data = [0; 46];
    data[..11].copy_from_slice(&[31, 139, 8, 0, 0, 0, 0, 0, 0, 255, 5]);
    let short = if cfg!(windows) { -5 } else { 251 };
    reject(&data[..45], "Z_BUF_ERROR", short);
    let code = if cfg!(windows) { -3 } else { 253 };
    let report = reject(&data, "Z_DATA_ERROR", code);
    let cause = "invalid code -- missing end-of-block";
    assert_eq!(report["error"]["detail"], cause);
    assert_eq!(report["error"]["summary"], format!("zlib: {cause}"));
}

#[test]
fn incomplete_gzip_name_reports_zlib_buffer_error() {
    // FNAME is present but the name has no terminating NUL.
    let payload = [31, 139, 8, 8, 0, 0, 0, 0, 0, 255, b'a'];
    let code = if cfg!(windows) { -5 } else { 251 };
    reject(&payload, "Z_BUF_ERROR", code);
}

#[test]
fn gzip_header_errors_preserve_the_zlib_cause() {
    let code = if cfg!(windows) { -3 } else { 253 };
    for (method, flags, cause) in [
        (9, 0, "unknown compression method"),
        (8, 32, "unknown header flags set"),
        (9, 32, "unknown compression method"),
    ] {
        let data = [31, 139, method, flags, 0, 0, 0, 0, 0, 255];
        let report = reject(&data, "Z_DATA_ERROR", code);
        assert_eq!(report["error"]["detail"], cause);
        assert_eq!(report["error"]["summary"], format!("zlib: {cause}"));
    }
}

// npm/cli 7acc3775 node-tar parse.js MAYBEEND. A valid V7 header
// declares 1025 bytes, but only 16 bytes of the first block arrive.
#[test]
fn truncated_body_has_tar_status_and_preserves_the_lock() {
    let mut archive = [0_u8; 512 + 16];
    let path = b"package/package.json";
    archive[..path.len()].copy_from_slice(path);
    archive[100..108].copy_from_slice(b"0000644\0");
    archive[124..136].copy_from_slice(b"00000002001\0");
    archive[148..156].fill(b' ');
    let sum: u32 = archive[..512].iter().copied().map(u32::from).sum();
    archive[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
    let summary = "TAR_BAD_ARCHIVE: Truncated input (needed 1536 more bytes, only 16 available)";
    reject_with_summary(&archive, "TAR_BAD_ARCHIVE", 1, summary);
}

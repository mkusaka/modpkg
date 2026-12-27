//! File fetcher scenarios adapted from pacote/test/file.js.
use flate2::{Compression, write::GzEncoder};
use modpkg_pacote::file::{manifest, tarball};
use serde_json::{Value, json};
use std::fs;

fn archive(pkg: Value) -> Vec<u8> {
    let mut tar = tar::Builder::new(GzEncoder::new(Vec::new(), Compression::default()));
    let mut header = tar::Header::new_gnu();
    let bytes = pkg.to_string();
    header.set_mode(0o644);
    header.set_size(bytes.len() as u64);
    tar.append_data(&mut header, "package/package.json", bytes.as_bytes())
        .unwrap();
    tar.into_inner().unwrap().finish().unwrap()
}

#[test]
fn file_manifest_and_integrity() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let bytes = archive(
        json!({"name":"@example/foo","version":"1.2.3","integrity":"ignored","resolved":"ignored","link":true,"bin":"./cli.js","funding":"https://example.invalid"}),
    );
    fs::create_dir(root.join("vendor")).unwrap();
    fs::write(root.join("vendor/foo.tgz"), &bytes).unwrap();
    let pkg = manifest(root, "./vendor/foo.tgz").unwrap();
    assert_eq!(pkg["resolved"], "file:vendor/foo.tgz");
    assert_eq!(pkg["name"], "@example/foo");
    assert!(pkg.get("link").is_none());
    assert_eq!(pkg["bin"], json!({"foo":"cli.js"}));
    assert_eq!(pkg["funding"], json!({"url":"https://example.invalid"}));
    let sri = pkg["integrity"].as_str().unwrap();
    assert!(sri.starts_with("sha512-"));
    assert_eq!(tarball(root, "file:vendor/foo.tgz", sri).unwrap(), bytes);
    fs::write(root.join("vendor/foo.tgz"), "changed").unwrap();
    assert!(
        tarball(root, "file:vendor/foo.tgz", sri)
            .unwrap_err()
            .to_string()
            .contains("EINTEGRITY")
    );
}

#[test]
fn malformed_and_external_tarballs() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("app");
    fs::create_dir(&root).unwrap();
    let outside = dir.path().join("outside.tgz");
    fs::write(&outside, archive(json!({"name":"valid","version":"1.0.0"}))).unwrap();
    for raw in [
        "file:../outside.tgz",
        "file:foo/../../outside.tgz",
        outside.to_str().unwrap(),
        "file:..\\outside.tgz",
    ] {
        assert!(manifest(&root, raw).unwrap_err().contains("EINVALIDFILE"));
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(dir.path(), root.join("link")).unwrap();
        assert!(
            manifest(&root, "link/outside.tgz")
                .unwrap_err()
                .contains("EINVALIDFILE")
        );
    }
    for pkg in [
        json!({}),
        json!({"name":"../bad","version":"1.0.0"}),
        json!({"name":"bad","version":"latest"}),
    ] {
        fs::write(root.join("bad.tgz"), archive(pkg)).unwrap();
        assert!(manifest(&root, "bad.tgz").is_err());
    }
}

// npm/pacote test/fetcher.js "tarball data", using the local generated archive.
#[test]
fn tarball_bytes_and_calculated_integrity() {
    let tmp = tempfile::tempdir().unwrap();
    let bytes = archive(json!({"name":"abbrev","version":"1.1.1"}));
    fs::write(tmp.path().join("abbrev-1.1.1.tgz"), &bytes).unwrap();
    let raw = "file:abbrev-1.1.1.tgz";
    let metadata = manifest(tmp.path(), raw).unwrap();
    let expected = modpkg_ssri::from_data(&bytes, "sha512")
        .unwrap()
        .to_string();
    assert_eq!(metadata["integrity"], expected);
    assert_eq!(tarball(tmp.path(), raw, &expected).unwrap(), bytes);
}

#[test]
fn missing_tarball() {
    let tmp = tempfile::tempdir().unwrap();
    let sri = modpkg_ssri::from_data(b"abc", "sha512")
        .unwrap()
        .to_string();
    let err = tarball(tmp.path(), "file:abbrev-1.1.1-not-found.tgz", &sri).unwrap_err();
    assert_eq!(err.kind(), std::io::ErrorKind::NotFound);
}

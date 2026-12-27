//! npm/pacote 453a0ad test/file.js. Archives and manifest from test/fixtures.
//! See fixtures/LICENSE.pacote and the license embedded in the abbrev archive.
use modpkg_pacote::file::FileFetcher;
use serde_json::{Value, json};
use std::fs;

const ABBREV: &[u8] = include_bytes!("fixtures/abbrev-1.1.1.tgz");

fn check_abbrev(full: bool) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let cache = root.join("cache");
    let file = root.join("test/fixtures/abbrev-1.1.1.tgz");
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, ABBREV).unwrap();
    let raw = "file:test/fixtures/abbrev-1.1.1.tgz";
    let fetcher = FileFetcher::open(root, raw, &cache, full).unwrap();
    assert_eq!(FileFetcher::TYPES, ["file"]);
    let resolved = file.canonicalize().unwrap();
    let original: Value =
        serde_json::from_str(include_str!("fixtures/abbrev-original.json")).unwrap();
    let slow: Value =
        serde_json::from_str(include_str!("fixtures/abbrev-manifest-file.json")).unwrap();
    let mut expected = if full { slow.clone() } else { original.clone() };
    expected["_from"] = raw.into();
    expected["_resolved"] = json!(resolved);
    expected["_integrity"] = slow["_integrity"].clone();
    expected["_id"] = slow["_id"].clone();
    let manifest = fetcher.manifest();
    assert!(std::ptr::eq(manifest, fetcher.manifest()));
    assert_eq!(*manifest, expected);
    let mut version = expected.clone();
    version["dist"] =
        json!({"tarball":format!("file:{}",resolved.display()),"integrity":expected["_integrity"]});
    assert_eq!(
        fetcher.packument("latest").unwrap(),
        json!({
            "name":"abbrev","dist-tags":{"latest":"1.1.1"},"versions":{"1.1.1":version}
        })
    );
    let dir = root.join("extract");
    fs::create_dir(&dir).unwrap();
    assert_eq!(
        fetcher.extract(&dir).unwrap(),
        json!({
            "from":raw,"resolved":resolved,"integrity":expected["_integrity"]
        })
    );
    assert_eq!(
        serde_json::from_slice::<Value>(&fs::read(dir.join("package.json")).unwrap()).unwrap(),
        original
    );
    let content = cache.join("content-v2/sha512/9e/77");
    assert_eq!(fs::read_dir(&content).unwrap().count(), 1);
    assert_eq!(fs::read(content.join("bdfc8890fe1cc8858ea97439db06dcfb0e33d32ab634d0fff3bcf4a6e69385925eb1b86ac69d79ff56d4cd35f36d01f67dff546d7a192ccd4f6a7138a2d1")).unwrap(), ABBREV);
}

#[test]
fn basic() {
    check_abbrev(false);
}

#[test]
fn with_readme() {
    check_abbrev(true);
}

fn bin_archive(name: &str, data: &[u8], integrity: &str) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let raw = format!("test/fixtures/{name}.tgz");
    let path = root.join(&raw);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, data).unwrap();
    let dest = root.join("extract");
    fs::create_dir(&dest).unwrap();
    let fetcher =
        FileFetcher::open(root, &format!("file:{raw}"), &root.join("cache"), false).unwrap();
    let result = fetcher.extract(&dest).unwrap();
    let script = dest.join("script.js");
    if name == "bin-missing" {
        assert_eq!(
            script.metadata().unwrap_err().kind(),
            std::io::ErrorKind::NotFound
        );
        return;
    }
    assert_eq!(
        result,
        json!({"from":format!("file:{raw}"),"integrity":integrity,"resolved":path.canonicalize().unwrap()})
    );
    assert!(script.is_file());
    #[cfg(windows)]
    assert!(!script.metadata().unwrap().permissions().readonly());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            script.metadata().unwrap().permissions().mode() & 0o111,
            0o111
        );
    }
}

#[test]
fn bin_missing() {
    bin_archive(
        "bin-missing",
        include_bytes!("fixtures/bin-missing.tgz"),
        "",
    );
}

#[test]
fn bin_good() {
    bin_archive(
        "bin-good",
        include_bytes!("fixtures/bin-good.tgz"),
        "sha512-Fx11OiHxV82CztnPk+k0S6H/66J4/eUzZEMGX2dJjP+Mxfrm8fSzE4SQG604zWk17ELZsOGENCdWSkvj4cpjUw==",
    );
}

#[test]
fn bin_object() {
    bin_archive(
        "bin-object",
        include_bytes!("fixtures/bin-object.tgz"),
        "sha512-TqzCjecWyQe8vqLbT0nv/OaWf0ptRZ2DnPmiuGUYJJb70shp02+/uu37IJSkM2ZEP1SAOeKrYrWPVIIYW+d//g==",
    );
}

#[test]
fn bin_string() {
    bin_archive(
        "bin-string",
        include_bytes!("fixtures/bin-string.tgz"),
        "sha512-iCc87DMYVMofO221ksAlMD88Zgsr4OIvqeX73KxTPikWaQPvBFZpzI9FGWnD4PTLTyJzOSETQh86+IwEidJRZg==",
    );
}

use modpkg_pacote::file::FileOptions;

#[test]
fn tarball_data() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(root.join("abbrev.tgz"), ABBREV).unwrap();
    let metadata: Value =
        serde_json::from_str(include_str!("fixtures/abbrev-manifest-file.json")).unwrap();
    let pin = metadata["_integrity"].as_str().unwrap();
    for integrity in [None, Some(pin)] {
        let f = FileFetcher::open_with_options(
            root,
            "abbrev.tgz",
            &root.join("cache"),
            &FileOptions {
                integrity,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(f.tarball(), ABBREV);
        assert_eq!(f.manifest()["_integrity"], pin);
    }
    let wrong = modpkg_ssri::from_data(b"other", "sha512")
        .unwrap()
        .to_string();
    assert!(
        FileFetcher::open_with_options(
            root,
            "abbrev.tgz",
            &root.join("cache"),
            &FileOptions {
                integrity: Some(&wrong),
                ..Default::default()
            }
        )
        .err()
        .unwrap()
        .starts_with("EINTEGRITY")
    );
}

#[test]
fn tarball_file() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(root.join("abbrev.tgz"), ABBREV).unwrap();
    for name in ["basic/1.tgz", "basic/2.tgz"] {
        let f = FileFetcher::open(root, "abbrev.tgz", &root.join("cache"), false).unwrap();
        let out = root.join(name);
        f.tarball_file(&out).unwrap();
        assert_eq!(fs::read(&out).unwrap(), ABBREV);
        assert_eq!(
            f.tarball_file(&out).unwrap_err().kind(),
            std::io::ErrorKind::AlreadyExists
        );
        assert_eq!(fs::read(&out).unwrap(), ABBREV);
    }
}

#[test]
fn tarball_write_failure() {
    struct FailedFlush;
    impl std::io::Write for FailedFlush {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Err(std::io::Error::other("fixture write failed"))
        }
    }
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(root.join("abbrev.tgz"), ABBREV).unwrap();
    let f = FileFetcher::open(root, "abbrev.tgz", &root.join("cache"), false).unwrap();
    assert_eq!(
        f.write_tarball(FailedFlush).unwrap_err().to_string(),
        "fixture write failed"
    );
}

#[test]
fn registry_replacement_modes() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(root.join("abbrev.tgz"), ABBREV).unwrap();
    for (mode, expected) in [
        (None, "registry.npmjs.org"),
        (Some("never"), "never"),
        (Some("always"), "always"),
    ] {
        let f = FileFetcher::open_with_options(
            root,
            "abbrev.tgz",
            &root.join("cache"),
            &FileOptions {
                replace_registry_host: mode,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(f.replace_registry_host(), expected);
    }
}

#[test]
fn known_manifest_bin_permissions() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let data = include_bytes!("fixtures/bin-object.tgz");
    fs::write(root.join("bin-object.tgz"), data).unwrap();
    let f = FileFetcher::open_with_options(
        root,
        "bin-object.tgz",
        &root.join("cache"),
        &FileOptions {
            registry: Some("https://registry.npmjs.org///"),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(f.registry(), "https://registry.npmjs.org");
    assert!(f.manifest()["bin"].is_object());
    let out = tempfile::tempdir().unwrap();
    let result = f.extract(out.path()).unwrap();
    assert_eq!(
        result,
        json!({"integrity":modpkg_ssri::from_data(data,"sha512").unwrap().to_string(),"from":"file:bin-object.tgz","resolved":root.join("bin-object.tgz").canonicalize().unwrap()})
    );
    let script = out.path().join("script.js");
    assert!(script.is_file());
    #[cfg(windows)]
    assert!(!script.metadata().unwrap().permissions().readonly());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            script.metadata().unwrap().permissions().mode() & 0o111,
            0o111
        );
    }
}

#[test]
fn integrity_options_are_immutable() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(root.join("abbrev.tgz"), ABBREV).unwrap();
    let cache = root.join("cache");
    // Supply correctly encoded digests because Rust SSRI enforces digest lengths.
    let hashes = ["sha1", "sha256", "sha512"]
        .map(|alg| modpkg_ssri::from_data(ABBREV, alg).unwrap().to_string());
    let multi = hashes.join(" ");
    let opts = FileOptions {
        integrity: Some(&multi),
        default_integrity_algorithm: Some("sha256"),
        ..Default::default()
    };
    let mut f = FileFetcher::open_with_options(root, "abbrev.tgz", &cache, &opts).unwrap();
    assert_eq!(f.integrity().preferred().algorithm, "sha512");
    let before = f.integrity().clone();
    f.set_integrity(None).unwrap();
    assert_eq!(f.integrity(), &before);
    assert_eq!(opts.integrity, Some(multi.as_str()));
    let defaults = FileOptions {
        default_integrity_algorithm: Some("sha256"),
        ..Default::default()
    };
    let mut g = FileFetcher::open_with_options(root, "abbrev.tgz", &cache, &defaults).unwrap();
    assert_eq!(g.integrity().preferred().algorithm, "sha256");
    g.set_integrity(Some(&hashes[2])).unwrap();
    assert!(defaults.integrity.is_none());
    assert_eq!(g.integrity().preferred().to_string(), hashes[2]);
    assert_eq!(g.integrity().preferred().algorithm, "sha512");
    let source = g.integrity().preferred().to_string();
    let entry = modpkg_ssri::metadata::Entry::parse(&source, true);
    assert_eq!(entry.source, hashes[2]);
    assert_eq!(entry.digest, hashes[2].strip_prefix("sha512-").unwrap());
    assert_eq!(entry.algorithm, "sha512");
    assert!(entry.options.is_empty());
    let prior = g.integrity().clone();
    let invalid = modpkg_ssri::from_data(b"incorrect", "sha384")
        .unwrap()
        .to_string();
    assert!(g.set_integrity(Some(&invalid)).is_err());
    assert_eq!(&prior, g.integrity());
}

#[test]
fn non_retriable_cache_error() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(root.join("abbrev.tgz"), ABBREV).unwrap();
    let cache = root.join("cache");
    let sri = modpkg_ssri::from_data(ABBREV, "sha512")
        .unwrap()
        .to_string();
    let pin = modpkg_ssri::Integrity::parse(&sri).unwrap();
    modpkg_cacache::write(&cache, &pin, ABBREV).unwrap();
    let hex = pin.preferred().hex_digest();
    let entry = cache
        .join("content-v2")
        .join("sha512")
        .join(&hex[..2])
        .join(&hex[2..4])
        .join(&hex[4..]);
    // Simulate an OS read error without mutating global fs functions.
    fs::remove_file(&entry).unwrap();
    fs::create_dir(&entry).unwrap();
    let error = fs::read(&entry).unwrap_err();
    let result = FileFetcher::open_with_options(
        root,
        "abbrev.tgz",
        &cache,
        &FileOptions {
            integrity: Some(&sri),
            ..Default::default()
        },
    );
    assert_eq!(result.err().unwrap(), error.to_string());
}

#[test]
fn file_not_found() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let name = "abbrev-not-found.tgz";
    let target = root.join("not-found.tgz");
    let result = FileFetcher::open(root, name, &root.join("cache"), false)
        .and_then(|fetcher| fetcher.tarball_file(&target).map_err(|e| e.to_string()));
    let error = result.unwrap_err();
    assert!(error.starts_with(&format!(
        "ENOENT: no such file or directory, open '{}'",
        root.join(name).display()
    )));
    assert!(error.contains("os error"));
    assert!(!target.exists());
}

//! File fetcher scenarios adapted from pacote/test/file.js.
use flate2::{Compression, write::GzEncoder};
use modpkg_pacote::file::{manifest, tarball};
use serde_json::{Value, json};
use std::fs;

fn archive(pkg: Value) -> Vec<u8> {
    archive_bytes(pkg.to_string().as_bytes())
}

fn archive_bytes(bytes: &[u8]) -> Vec<u8> {
    let mut tar = tar::Builder::new(GzEncoder::new(Vec::new(), Compression::default()));
    let mut header = tar::Header::new_gnu();
    header.set_mode(0o644);
    header.set_size(bytes.len() as u64);
    tar.append_data(&mut header, "package/package.json", bytes)
        .unwrap();
    tar.into_inner().unwrap().finish().unwrap()
}

// npm/pacote lib/file.js manifest() reads through @npmcli/package-json.
// npm/cli 7acc3775 json-parse-even-better-errors strips /^\uFEFF/ once.
#[test]
fn tarball_manifest_accepts_only_one_initial_bom() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    for prefix in ["", "\u{feff}", "\u{feff}\u{feff}", " \u{feff}"] {
        let json = format!(r#"{prefix}{{"name":"sample","version":"1.0.0"}}"#);
        fs::write(root.join("a.tgz"), archive_bytes(json.as_bytes())).unwrap();
        let result = manifest(root, "a.tgz");
        if prefix.is_empty() || prefix == "\u{feff}" {
            assert_eq!(result.unwrap()["name"], "sample");
        } else {
            assert!(result.unwrap_err().starts_with("EJSONPARSE:"));
        }
    }
}

// npm/pacote lib/file.js and @npmcli/package-json lib/read-package.js.
// Node decodes UTF-8 before JSON.parse, without changing the archive bytes.
#[test]
fn tarball_manifest_decodes_utf8_before_json_parsing() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let data = b"{\"name\":\"sample\",\"version\":\"1.0.0\",\"description\":\"bad\xff\"}";
    let bytes = archive_bytes(data);
    fs::write(root.join("a.tgz"), &bytes).unwrap();
    let pkg = manifest(root, "a.tgz").unwrap();
    assert_eq!(pkg["description"], "bad\u{fffd}");
    let fetcher = modpkg_pacote::open_file(root, "a.tgz", &root.join("cache")).unwrap();
    assert_eq!(fetcher.manifest()["description"], "bad\u{fffd}");
    assert_eq!(fetcher.tarball(), bytes.as_slice());

    fs::write(root.join("a.tgz"), archive_bytes(b"{\xff}")).unwrap();
    let err = manifest(root, "a.tgz").unwrap_err();
    assert!(err.starts_with("EJSONPARSE:"));
    let opened = modpkg_pacote::open_file(root, "a.tgz", &root.join("cache"));
    assert_eq!(opened.err().unwrap(), err);
}

// npm/pacote v22.0.1 lib/file.js manifest() and extract() both
// dispatch to PackageJson.normalize when fullReadJson is disabled.
#[test]
fn falsy_manifests_keep_normalization_errors_separate_from_tar_errors() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let cache = root.join("cache");
    for value in [Value::Null, json!(false), json!(0), json!("")] {
        let data = archive(value);
        fs::write(root.join("sample.tgz"), &data).unwrap();
        let expected = modpkg_package_json::NO_CONTENT;
        assert_eq!(manifest(root, "sample.tgz").unwrap_err(), expected);
        let opened = modpkg_pacote::open_file(root, "sample.tgz", &cache);
        assert_eq!(opened.err().unwrap(), expected);
        let dest = tempfile::tempdir().unwrap();
        let error = modpkg_pacote::file::extract(&data, dest.path()).unwrap_err();
        assert_eq!(error.to_string(), expected);
    }
}

// npm/pacote v22.0.1 test/fetcher.js "tarballFile" and "extract".
// lib/fetcher.js #toFile and #extract emit different JSON field orders.
#[test]
fn file_reports_keep_the_upstream_field_order() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path();
    let data = archive(json!({"name":"demo","version":"1.0.0"}));
    fs::write(path.join("demo.tgz"), data).unwrap();
    let f = modpkg_pacote::open_file(path, "demo.tgz", &path.join("cache")).unwrap();
    let copy = f.tarball_file_with_info(&path.join("copy.tgz")).unwrap();
    let dest = tempfile::tempdir().unwrap();
    let unpacked = f.extract(dest.path()).unwrap();
    assert_eq!(copy, unpacked);
    for (report, keys) in [
        (copy, ["integrity", "resolved", "from"]),
        (unpacked, ["resolved", "integrity", "from"]),
    ] {
        let map = report.as_object().unwrap();
        assert_eq!(map.keys().map(String::as_str).collect::<Vec<_>>(), keys);
    }
}

// npm/pacote v22.0.1 lib/fetcher.js #istream and test/fetcher.js
// "extract": only a source read adds a freshly calculated SHA-512 digest.
#[test]
fn source_reads_add_the_default_digest_after_checking_the_requested_one() {
    use modpkg_pacote::file::{FileFetcher, FileOptions};
    use modpkg_ssri::{Integrity, from_data};

    let bytes = archive(json!({"name":"demo","version":"1.0.0"}));
    let strong = from_data(&bytes, "sha512").unwrap();
    for algorithm in ["sha1", "sha256", "sha384"] {
        let root = tempfile::tempdir().unwrap();
        let cache = root.path().join("cache");
        let path = root.path().join("pkg.tgz");
        let pin = from_data(&bytes, algorithm).unwrap().to_string();
        let options = FileOptions {
            integrity: Some(&pin),
            ..Default::default()
        };
        let open = || FileFetcher::open_checked(root.path(), "pkg.tgz", &cache, &options);

        fs::write(&path, b"wrong").unwrap();
        let err = open().err().unwrap();
        assert_eq!(err.checksum.unwrap().algorithm, algorithm);
        fs::write(&path, &bytes).unwrap();
        let source = open().unwrap();
        assert_eq!(source.manifest()["_integrity"], format!("{pin} {strong}"));
        let cached = modpkg_cacache::read(&cache, source.integrity()).unwrap();
        assert_eq!(cached, bytes);

        let weak = Integrity::parse(&pin).unwrap();
        modpkg_cacache::write(&cache, &weak, &bytes).unwrap();
        fs::write(&path, b"unused").unwrap();
        let hit = open().unwrap();
        assert_eq!(hit.manifest()["_integrity"], pin);
        assert_eq!(hit.tarball(), bytes.as_slice());
    }
}

// npm/pacote v22.0.1 test/fetcher.js "set integrity, pick default algo"
// and "replace opts defaults to default registry", including empty options.
#[test]
fn empty_file_options_use_fetcher_defaults() {
    use modpkg_pacote::file::{FileFetcher, FileOptions};

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let bytes = archive(json!({"name":"demo","version":"1.0.0"}));
    fs::write(root.join("demo.tgz"), bytes).unwrap();
    for value in [None, Some("")] {
        let options = FileOptions {
            registry: value,
            replace_registry_host: value,
            default_integrity_algorithm: value,
            ..Default::default()
        };
        let cache = root.join("cache");
        let file = FileFetcher::open_with_options(root, "demo.tgz", &cache, &options).unwrap();
        assert_eq!(file.registry(), "https://registry.npmjs.org");
        assert_eq!(file.replace_registry_host(), "registry.npmjs.org");
        assert_eq!(file.integrity().preferred().algorithm, "sha512");
        assert_eq!(options.registry, value);
        assert_eq!(options.default_integrity_algorithm, value);
    }
}

// npm/pacote v22.0.1 lib/file.js packument() and test/file.js "basic".
// Standalone metadata inspection does not install an unversioned dependency.
#[test]
fn local_packuments_distinguish_absent_and_null_fields() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let cache = root.join("cache");
    for (pkg, key, tags) in [
        (json!({}), "undefined", json!({})),
        (json!({"name":"demo"}), "undefined", json!({})),
        (json!({"version":null}), "null", json!({"beta":null})),
        (json!({"version":"1.2"}), "1.2", json!({"beta":"1.2"})),
    ] {
        fs::write(root.join("demo.tgz"), archive(pkg.clone())).unwrap();
        let source = modpkg_pacote::open_file(root, "demo.tgz", &cache).unwrap();
        let pack = source.packument("beta").unwrap();
        assert_eq!(pack.get("name"), pkg.get("name"));
        assert_eq!(pack["dist-tags"], tags);
        let version = &pack["versions"][key];
        assert_eq!(version.get("version"), pkg.get("version"));
        assert_eq!(
            version["dist"]["integrity"],
            source.manifest()["_integrity"]
        );
        assert!(manifest(root, "demo.tgz").is_err());
    }
}

// npm/pacote v22.0.1 lib/file.js packument() uses [mani.version] as a
// property key but keeps the original JSON value under dist-tags.
#[test]
fn packument_coerces_only_the_computed_version_key() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let cache = root.join("cache");
    for (value, key) in [
        (json!(0), "0"),
        (json!(23), "23"),
        (json!(1e21), "1e+21"),
        (json!(true), "true"),
        (json!(false), "false"),
        (json!(["1", null, "2"]), "1,,2"),
        (json!({}), "[object Object]"),
    ] {
        let pkg = json!({"name":"demo","version":value});
        fs::write(root.join("demo.tgz"), archive(pkg)).unwrap();
        let source = modpkg_pacote::open_file(root, "demo.tgz", &cache).unwrap();
        let pack = source.packument("latest").unwrap();
        assert_eq!(pack["versions"][key]["version"], value);
        assert_eq!(pack["dist-tags"]["latest"], value);
        assert_eq!(source.manifest()["version"], value);
        assert!(manifest(root, "demo.tgz").is_err());
    }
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

// npm/pacote v22.0.1 lib/file.js manifest() delegates to extract().
// Keep node-tar's gzip failure distinct from an invalid tar header on
// both the standalone fetcher and local dependency metadata paths.
#[test]
fn file_fetcher_preserves_decoder_errors_during_manifest_loading() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let data = archive(json!({"name":"sample","version":"1.0.0"}));
    let size = data.len();
    let mut crc = data.clone();
    crc[size - 8] ^= 1;
    let mut length = data.clone();
    length[size - 4] ^= 1;
    for (bytes, expected) in [
        (crc.as_slice(), "Z_DATA_ERROR: incorrect data check"),
        (length.as_slice(), "Z_DATA_ERROR: incorrect length check"),
        (&data[..size - 1], "Z_BUF_ERROR:"),
        (&b"not a tar"[..], "ETAR: unrecognized archive"),
    ] {
        fs::write(root.join("broken.tgz"), bytes).unwrap();
        let cache = root.join("cache");
        let error = modpkg_pacote::open_file(root, "broken.tgz", &cache)
            .err()
            .unwrap();
        assert!(error.starts_with(expected), "{error}");
        assert_eq!(manifest(root, "broken.tgz").unwrap_err(), error);
    }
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

// npm-package-arg e63b9418 lib/npa.js fromFile and npm/pacote
// test/file.js "basic": relative URL aliases use the same package bytes.
#[test]
fn relative_url_spellings_keep_the_project_boundary() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let data = archive(json!({"name":"demo","version":"1.0.0"}));
    fs::write(root.join("demo.tgz"), &data).unwrap();
    for raw in [
        "file:./demo.tgz",
        "file:/./demo.tgz",
        "file://./demo.tgz",
        "file:///./demo.tgz",
    ] {
        let pkg = manifest(root, raw).unwrap();
        assert_eq!(pkg["resolved"], "file:demo.tgz");
        let sri = pkg["integrity"].as_str().unwrap();
        assert_eq!(tarball(root, raw, sri).unwrap(), data);
    }
    for raw in [
        "/./demo.tgz",
        "file:////./demo.tgz",
        "file:///./../demo.tgz",
        "file:///demo.tgz",
    ] {
        assert!(manifest(root, raw).unwrap_err().contains("EINVALIDFILE"));
    }
}

#[test]
fn missing_tarball() {
    // npm/pacote v22.0.1 test/fetcher.js "extract" file-not-found
    // reports open and the requested filename without an OS suffix.
    let root = tempfile::tempdir().unwrap();
    let cache = root.path().join("cache");
    fs::write(root.path().join("file"), "data").unwrap();
    let check = |path: &str, reason: &str| {
        let file = std::path::absolute(root.path().join(path)).unwrap();
        let expected = format!("{reason}, open '{}'", file.display());
        let spec = format!("file:{path}");
        let result = modpkg_pacote::open_file(root.path(), &spec, &cache);
        assert_eq!(result.err().unwrap(), expected);
        assert_eq!(manifest(root.path(), &spec).unwrap_err(), expected);
    };
    check("missing.tgz", "ENOENT: no such file or directory");
    #[cfg(unix)]
    check("file/test.tgz", "ENOTDIR: not a directory");
    let tmp = tempfile::tempdir().unwrap();
    let sri = modpkg_ssri::from_data(b"abc", "sha512")
        .unwrap()
        .to_string();
    let err = tarball(tmp.path(), "file:abbrev-1.1.1-not-found.tgz", &sri).unwrap_err();
    assert_eq!(err.kind(), std::io::ErrorKind::NotFound);
}

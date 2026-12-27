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

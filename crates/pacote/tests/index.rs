//! npm/pacote 453a0ad test/index.js and tap-snapshots/test/index.js.test.cjs.
//! See fixtures/LICENSE.pacote and the license in the original archive.
use modpkg_pacote as pacote;
use serde_json::{Value, json};
use std::{any::TypeId, fs};

fn same<T: 'static, U: 'static>() {
    assert_eq!(TypeId::of::<T>(), TypeId::of::<U>());
}

#[test]
fn public_api() {
    const ARCHIVE: &[u8] = include_bytes!("fixtures/abbrev-1.1.1.tgz");
    const SPEC: &str = "file:test/fixtures/abbrev-1.1.1.tgz";
    const SRI: &str = concat!(
        "sha512-nne9/IiQ/hzIhY6pdDnbBtz7DjPTKrY00P/zvPSm5pOFkl6xuGrGnXn/",
        "VtTNNfNtAfZ9/1RtehkszU9qcTii0Q=="
    );
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let cache = root.join("cache");
    let path = root.join("test/fixtures/abbrev-1.1.1.tgz");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, ARCHIVE).unwrap();
    let resolved = path.canonicalize().unwrap();
    let source = pacote::open_file(root, SPEC, &cache).unwrap();
    assert_eq!(source.resolve(), resolved.to_str().unwrap());
    let info = json!({"from":SPEC,"resolved":resolved,"integrity":SRI});
    let dest = root.join("extract");
    fs::create_dir(&dest).unwrap();
    assert_eq!(source.extract(&dest).unwrap(), info);

    let mut expected: Value =
        serde_json::from_str(include_str!("fixtures/abbrev-original.json")).unwrap();
    expected["_from"] = SPEC.into();
    expected["_id"] = "abbrev@1.1.1".into();
    expected["_integrity"] = SRI.into();
    expected["_resolved"] = json!(resolved);
    assert_eq!(source.manifest(), &expected);
    let mut version = expected.clone();
    let tarball = format!("file:{}", resolved.display());
    version["dist"] = json!({"integrity":SRI,"tarball":tarball});
    assert_eq!(
        source.packument("latest").unwrap(),
        json!({"name":"abbrev","dist-tags":{"latest":"1.1.1"},"versions":{"1.1.1":version}})
    );
    assert_eq!(source.tarball(), ARCHIVE);
    let copy = root.join("tarball.tgz");
    assert_eq!(source.tarball_file_with_info(&copy).unwrap(), info);
    assert_eq!(fs::read(copy).unwrap(), ARCHIVE);
    let stream = root.join("stream.tgz");
    source
        .write_tarball(fs::File::create(&stream).unwrap())
        .unwrap();
    assert_eq!(fs::read(stream).unwrap(), ARCHIVE);
    let reopened = pacote::open_file(root, SPEC, &cache).unwrap();
    assert_eq!(reopened.manifest(), &expected);

    same::<pacote::DirFetcher<'static>, pacote::dir::DirFetcher<'static>>();
    same::<pacote::FileFetcher, pacote::file::FileFetcher>();
    same::<pacote::GitFetcher<'static>, pacote::git::GitFetcher<'static>>();
    same::<pacote::RegistryFetcher<'static>, pacote::registry::RegistryFetcher<'static>>();
    same::<pacote::RemoteFetcher<'static>, pacote::remote::RemoteFetcher<'static>>();
}

#[test]
fn local_dispatch_does_not_open_other_sources() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let cache = root.join("cache");
    for spec in ["file:.", "abbrev", "https://example.invalid/abbrev.tgz"] {
        let error = pacote::open_file(root, spec, &cache).err().unwrap();
        assert_eq!(error, "ENOTSUP: expected a local tarball");
    }
    assert!(!cache.exists());
}

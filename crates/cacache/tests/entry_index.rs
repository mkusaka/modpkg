//! Translated npm/cacache test/entry-index.find.js and test/ls.js fixtures.
use modpkg_cacache::entry_index::{bucket_path, find, ls};
use modpkg_ssri::from_data;
use serde_json::json;
use std::{fs, io::Write, path::Path};
fn append(cache: &Path, key: &str, sri: Option<&str>) {
    let path = bucket_path(cache, key).unwrap();
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let entry =
        json!({"key":key,"integrity":sri,"time":12345,"metadata":"omgsometa","size":5}).to_string();
    let hash = from_data(entry.as_bytes(), "sha1").unwrap().hex_digest();
    let mut file = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .unwrap();
    write!(file, "\n{hash}\t{entry}\ninvalid\t{{}}").unwrap();
}
#[test]
fn hit_miss_and_deletion() {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    assert!(find(d, "whatever").unwrap().is_none());
    append(d, "whatever", Some("whatnot-deadbeef"));
    let info = find(d, "whatever").unwrap().unwrap();
    assert_eq!(
        info,
        json!({"key":"whatever","integrity":"whatnot-deadbeef","time":12345,"metadata":"omgsometa","size":5})
    );
    append(d, "whatever", Some("sha1-next"));
    assert_eq!(ls(d).unwrap()["whatever"]["integrity"], "sha1-next");
    append(d, "whatever", None);
    assert!(find(d, "whatever").unwrap().is_none());
    assert!(ls(d).unwrap().is_empty());
}
#[test]
fn case_sensitive_and_path_breaking_keys() {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    for key in [
        "jsonstream",
        "JSONStream",
        ";;!registry\nhttps://registry.npmjs.org/back \\ slash@Cool™?",
    ] {
        append(d, key, Some("sha1-deadbeef"));
        assert_eq!(find(d, key).unwrap().unwrap()["key"], key);
    }
    assert!(find(d, "jsonStream").unwrap().is_none());
    assert_eq!(ls(d).unwrap().len(), 3);
}

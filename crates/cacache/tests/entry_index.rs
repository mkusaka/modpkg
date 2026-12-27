//! Translated npm/cacache test/entry-index.find.js and test/ls.js fixtures.
use modpkg_cacache::entry_index::{bucket_path, find, ls};
use modpkg_ssri::from_data;
use serde_json::json;
use std::{fs, io::Write, path::Path};
fn append(cache: &Path, key: &str, sri: Option<&str>) {
    append_record(
        cache,
        key,
        json!({"key":key,"integrity":sri,"time":12345,"metadata":"omgsometa","size":5}),
    );
}
fn append_record(cache: &Path, key: &str, record: serde_json::Value) {
    let path = bucket_path(cache, key).unwrap();
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let entry = record.to_string();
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

#[test]
fn missing_cache_and_unrelated_keys() {
    let temp = tempfile::tempdir().unwrap();
    let d = temp.path().join("adirectorythatdoesnotexit");
    assert!(find(&d, "whatever").unwrap().is_none());
    assert!(ls(&d).unwrap().is_empty());
    assert!(!d.exists());
    for key in ["foo", "w/e"] {
        append_record(&d, key, json!({"key":key}));
    }
    assert!(find(&d, "whatever").unwrap().is_none());
}

#[test]
fn unusual_keys_preserve_metadata() {
    let temp = tempfile::tempdir().unwrap();
    let d = temp.path();
    let long = (0..10000).map(|n| n.to_string()).collect::<String>();
    for (key, metadata, size) in [
        (
            ";;!registry\nhttps://registry.npmjs.org/back \\ slash@Cool™?",
            "omgsometa",
            9,
        ),
        (long.as_str(), "woo", 10),
    ] {
        let entry = json!({"key":key,"integrity":"sha1-deadbeef","time":12345,"metadata":metadata,"size":size});
        append_record(d, key, entry.clone());
        assert_eq!(find(d, key).unwrap().unwrap(), entry);
    }
}

#[test]
fn last_valid_record_wins_even_if_older() {
    let temp = tempfile::tempdir().unwrap();
    let d = temp.path();
    let key = "whatever";
    append_record(
        d,
        key,
        json!({"key":key,"integrity":"sha1-deadbeef","time":54321}),
    );
    let mut file = fs::OpenOptions::new()
        .append(true)
        .open(bucket_path(d, key).unwrap())
        .unwrap();
    file.write_all(b"\n{\"key\": \"whatever\"\noway").unwrap();
    assert_eq!(find(d, key).unwrap().unwrap()["integrity"], "sha1-deadbeef");
    append_record(
        d,
        key,
        json!({"key":key,"integrity":"sha1-bada55","time":12345}),
    );
    assert_eq!(find(d, key).unwrap().unwrap()["integrity"], "sha1-bada55");
}

#[test]
fn conflicting_bucket_preserves_distinct_keys() {
    let temp = tempfile::tempdir().unwrap();
    let d = temp.path();
    let key = "whatever";
    let entry =
        json!({"key":key,"integrity":"sha1-deadbeef","time":12345,"metadata":"yay","size":8});
    append_record(d, key, json!({"key":"ohnoes","integrity":"sha1-welp!"}));
    append_record(d, key, entry.clone());
    append_record(d, key, json!({"key":"nope","integrity":"sha1-bada55"}));
    assert_eq!(find(d, key).unwrap().unwrap(), entry);
    let listing = ls(d).unwrap();
    assert_eq!(listing[key], entry);
    assert_eq!(listing["nope"]["integrity"], "sha1-bada55");
    assert_eq!(listing["ohnoes"]["integrity"], "sha1-welp!");
}

#[test]
fn listing_skips_garbage_and_deleted_entries() {
    let temp = tempfile::tempdir().unwrap();
    let d = temp.path();
    append(d, "whatever", Some("sha512-deadbeef"));
    fs::write(d.join("index-v5/garbage"), "hello world").unwrap();
    let listing = ls(d).unwrap();
    assert_eq!(listing.len(), 1);
    assert_eq!(listing["whatever"]["key"], "whatever");
    append(d, "whatnot", Some("sha512-bada55"));
    append(d, "whatwhere", Some("sha512-bada55e5"));
    append(d, "whatnot", None);
    let listing = ls(d).unwrap();
    assert_eq!(listing.len(), 2);
    assert!(listing.contains_key("whatever"));
    assert!(listing.contains_key("whatwhere"));
}

#[test]
fn formatted_listing_preserves_colliding_keys() {
    let tmp = tempfile::tempdir().unwrap();
    let cache = tmp.path();
    for (key, sri, size) in [
        ("whatever", "sha512-deadbeef", 5),
        ("whatev", "sha512-bada55", 99234234),
    ] {
        append_record(
            cache,
            "whatever",
            json!({"key":key,"time":12345,"integrity":sri,"metadata":null,"size":size}),
        );
    }
    let raw = ls(cache).unwrap();
    let formatted = modpkg_cacache::entry_index::listing(cache)
        .unwrap()
        .collect::<Vec<_>>();
    assert_eq!(formatted.len(), 2);
    for mut item in formatted {
        let path = item.as_object_mut().unwrap().remove("path").unwrap();
        assert!(Path::new(path.as_str().unwrap()).starts_with(cache.join("content-v2/sha512")));
        assert_eq!(item, raw[item["key"].as_str().unwrap()]);
    }
}

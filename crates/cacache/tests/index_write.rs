//! npm/cacache test/entry-index*.js and test/ls.js.
use modpkg_cacache::entry_index::*;
use modpkg_ssri::from_data;
use serde_json::{Value, json};
use std::{fs, io::Write, path::Path};
const SRI: &str = "sha512-deadbeef";
fn add(cache: &Path, key: &str, meta: Value) -> Value {
    insert(
        cache,
        key,
        Some(SRI),
        EntryOptions {
            time: None,
            size: Some(999),
            metadata: Some(meta),
        },
    )
    .unwrap()
    .unwrap()
}

// Extend npm/cacache v21.0.1 test/entry-index.js and test/ls.js.
#[test]
fn empty_integrity_shadows_an_older_record_without_rewriting_the_bucket() {
    let tmp = tempfile::tempdir().unwrap();
    let cache = tmp.path();
    let key = "empty";
    add(cache, key, json!(1));
    let result = insert(cache, key, Some(""), Default::default()).unwrap();
    assert!(result.is_none());
    assert!(find(cache, key).unwrap().is_none());
    assert!(info(cache, key).unwrap().is_none());
    assert!(listing(cache).unwrap().next().is_none());
    let entries = bucket_entries(&bucket_path(cache, key).unwrap()).unwrap();
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0]["integrity"], SRI);
    assert_eq!(entries[1]["integrity"], "");
    let latest = add(cache, key, json!(2));
    assert_eq!(info(cache, key).unwrap(), Some(latest));
}

// Extend npm/cacache v21.0.1 test/entry-index.js and test/ls.js.
#[test]
fn formatted_entries_hide_extra_bucket_fields_and_recompute_path() {
    let tmp = tempfile::tempdir().unwrap();
    let cache = tmp.path();
    let expected = add(cache, "x", json!({"unknown": 1}));
    let mut raw = expected.clone();
    raw["unknown"] = json!(true);
    raw["path"] = json!("ignored");
    let path = bucket_path(cache, "x").unwrap();
    let body = raw.to_string();
    let hash = from_data(body.as_bytes(), "sha1").unwrap().hex_digest();
    fs::write(&path, format!("\n{hash}\t{body}")).unwrap();

    assert_eq!(info(cache, "x").unwrap().unwrap(), expected);
    assert_eq!(listing(cache).unwrap().collect::<Vec<_>>(), [expected]);
    assert_eq!(bucket_entries(&path).unwrap(), [raw]);
}

#[test]
fn insertion_header_and_metadata() {
    let tmp = tempfile::tempdir().unwrap();
    let cache = tmp.path();
    let mut result = add(cache, "foo", json!("foo"));
    assert_eq!(info(cache, "foo").unwrap().unwrap(), result);
    let data = fs::read_to_string(bucket_path(cache, "foo").unwrap()).unwrap();
    let (hash, body) = data.strip_prefix('\n').unwrap().split_once('\t').unwrap();
    assert_eq!(
        hash,
        from_data(body.as_bytes(), "sha1").unwrap().hex_digest()
    );
    assert_eq!(
        result.as_object_mut().unwrap().remove("path"),
        Some(json!(
            cache
                .join("content-v2")
                .join("sha512")
                .join("75")
                .join("e6")
                .join("9d6de79f")
        ))
    );
    assert!(result["time"].as_u64().unwrap() > 0);
    assert_eq!(result, serde_json::from_str::<Value>(body).unwrap());
    assert_eq!(
        result,
        json!({"time":result["time"],"key":"foo","metadata":"foo","size":999,"integrity":SRI})
    );
    add(cache, "foo", json!({"foo":"bar"}));
    assert_eq!(
        find(cache, "foo").unwrap().unwrap()["metadata"],
        json!({"foo":"bar"})
    );
}

#[test]
fn append_to_existing_and_corrupted_buckets() {
    let tmp = tempfile::tempdir().unwrap();
    let cache = tmp.path();
    let path = bucket_path(cache, "foo").unwrap();
    add(cache, "foo", json!(1));
    add(cache, "foo", json!(2));
    let initial = bucket_entries(&path).unwrap();
    assert_eq!(initial.len(), 2);
    assert_eq!(initial[0]["metadata"], 1);
    assert_eq!(initial[1]["metadata"], 2);
    let bad = b"{invalid";
    let hash = from_data(bad, "sha1").unwrap().hex_digest();
    write!(
        fs::OpenOptions::new().append(true).open(&path).unwrap(),
        "\n{hash}\t{{invalid\ntruncated"
    )
    .unwrap();
    assert_eq!(bucket_entries(&path).unwrap(), initial);
    assert_eq!(find(cache, "foo").unwrap().unwrap(), initial[1]);
    add(cache, "foo", json!(3));
    let after = bucket_entries(&path).unwrap();
    assert_eq!(after.len(), 3);
    assert_eq!(after[..2], initial);
    assert_eq!(after[2]["metadata"], 3);
}

// npm/cacache v21.0.1 lib/entry-index.js _bucketEntries and
// test/entry-index.js: a deletion must still shadow the previous value.
#[test]
fn only_the_first_tab_delimited_body_is_verified_and_parsed() {
    let tmp = tempfile::tempdir().unwrap();
    let cache = tmp.path();
    let key = "foo";
    let path = bucket_path(cache, key).unwrap();
    add(cache, key, json!("one\ttwo"));
    let append = |bytes: &[u8]| {
        let mut file = fs::OpenOptions::new().append(true).open(&path).unwrap();
        file.write_all(bytes).unwrap();
    };
    append(b"\tignored");
    let first = find(cache, key).unwrap().unwrap();
    assert_eq!(first["metadata"], "one\ttwo");

    // A valid hash for another field must not admit this record.
    let hash = from_data(b"{}", "sha1").unwrap().hex_digest();
    append(format!("\n{hash}\t{{\"key\":\"foo\",\"integrity\":null}}\t{{}}").as_bytes());
    assert_eq!(find(cache, key).unwrap().unwrap(), first);

    delete(cache, key, false).unwrap();
    append(b"\tignored");
    assert!(find(cache, key).unwrap().is_none());
    assert_eq!(bucket_entries(&path).unwrap().len(), 2);
}

#[test]
fn unusual_insert_keys() {
    let tmp = tempfile::tempdir().unwrap();
    let cache = tmp.path();
    let long = (0..10000).map(|i| i.to_string()).collect::<String>();
    let keys = [
        "foo",
        "FOO",
        ";;!registry\nhttps://registry.npmjs.org/back \\ slash@Cool™?",
        &long,
    ];
    for key in keys {
        add(cache, key, json!(key));
    }
    for key in keys {
        let entries = bucket_entries(&bucket_path(cache, key).unwrap()).unwrap();
        assert_eq!(entries.len(), 1);
        let item = &entries[0];
        assert_eq!(item["key"], key);
        assert_eq!(item["metadata"], key);
        assert_eq!(item["size"], 999);
        assert_eq!(item["integrity"], SRI);
    }
}

#[test]
fn hit_with_display_only_integrity() {
    let tmp = tempfile::tempdir().unwrap();
    let cache = tmp.path();
    insert(
        cache,
        "whatever",
        Some("whatnot-deadbeef"),
        EntryOptions {
            time: Some(12345),
            size: Some(5),
            metadata: Some(json!("omgsometa")),
        },
    )
    .unwrap();
    let item = info(cache, "whatever").unwrap().unwrap();
    assert_eq!(
        item,
        json!({"key":"whatever","integrity":"whatnot-deadbeef","time":12345,"size":5,"metadata":"omgsometa","path":cache.join("content-v2").join("whatnot").join("75").join("e6").join("9d6de79f")})
    );
    assert!(read_entry(cache, &item).is_err());
}

#[test]
fn compact_newest_with_validation_and_deletion_barriers() {
    let key = "my-test-key";
    let sri = from_data(b"foobarbaz", "sha512").unwrap().to_string();
    for (revisions, deleted, validate, expected) in [
        ([1, 2, 2, 1], vec![], false, vec![1, 2]),
        ([1, 2, 3, 4], vec![3], false, vec![4]),
        ([1, 2, 2, 1], vec![], true, vec![2]),
        ([1, 2, 2, 1], vec![1, 2], true, vec![2]),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let cache = tmp.path();
        for (i, rev) in revisions.into_iter().enumerate() {
            insert(
                cache,
                key,
                (!deleted.contains(&rev)).then_some(sri.as_str()),
                EntryOptions {
                    time: Some(i as u64 + 1),
                    metadata: Some(json!({"rev":rev})),
                    size: None,
                },
            )
            .unwrap();
        }
        let path = bucket_path(cache, key).unwrap();
        assert_eq!(bucket_entries(&path).unwrap().len(), 4);
        let valid = |v: &Value| v["metadata"]["rev"].as_i64().unwrap() > 1;
        let compacted = compact(
            cache,
            key,
            |a, b| a["metadata"]["rev"] == b["metadata"]["rev"],
            if validate { Some(&valid) } else { None },
        )
        .unwrap();
        let stored = bucket_entries(&path).unwrap();
        assert_eq!(stored.len(), expected.len());
        assert_eq!(compacted.len(), expected.len());
        for ((entry, disk), rev) in compacted.iter().zip(stored.iter().rev()).zip(expected) {
            assert_eq!(entry["metadata"]["rev"], rev);
            assert_eq!(entry["integrity"].is_null(), deleted.contains(&rev));
            assert_eq!(
                entry["time"],
                revisions.iter().rposition(|&r| r == rev).unwrap() + 1
            );
            assert_eq!(entry["time"], disk["time"]);
        }
    }
}

#[test]
fn list_and_fully_remove() {
    let tmp = tempfile::tempdir().unwrap();
    let cache = tmp.path();
    let a = add(cache, "whatever", json!("omgsometa"));
    let b = add(cache, "whatnot", Value::Null);
    let c = add(cache, "whatwhere", Value::Null);
    assert_eq!(
        listing(cache).unwrap().collect::<Vec<_>>(),
        [a.clone(), b, c.clone()]
    );
    delete(cache, "whatnot", false).unwrap();
    assert_eq!(listing(cache).unwrap().collect::<Vec<_>>(), [a, c]);
    let bucket = bucket_path(cache, "whatnot").unwrap();
    let events = bucket_entries(&bucket).unwrap();
    assert_eq!(events.len(), 2);
    assert_eq!(events[1]["integrity"], Value::Null);
    delete(cache, "whatnot", true).unwrap();
    assert_eq!(
        bucket_entries(&bucket).unwrap_err().kind(),
        std::io::ErrorKind::NotFound
    );
}

#[test]
fn directory_in_place_of_bucket_is_an_error() {
    let tmp = tempfile::tempdir().unwrap();
    let cache = tmp.path();
    fs::create_dir_all(bucket_path(cache, "foo").unwrap()).unwrap();
    assert!(insert(cache, "foo", Some(SRI), Default::default()).is_err());
    assert!(find(cache, "foo").is_err());
}

#[test]
fn new_http_variants_share_one_create_only_bucket_and_keep_the_last_record_current() {
    let tmp = tempfile::tempdir().unwrap();
    let cache = tmp.path();
    let key = "make-fetch-happen:request-cache:https://registry.example.test/fixture";
    let first =
        modpkg_ssri::Integrity::parse(&from_data(b"compact", "sha512").unwrap().to_string())
            .unwrap();
    let last =
        modpkg_ssri::Integrity::parse(&from_data(b"full", "sha512").unwrap().to_string()).unwrap();
    let publish = || {
        seed_variants(
            cache,
            key,
            Some(SeedEntry {
                integrity: &first,
                size: 7,
                time: 1,
                metadata: json!({"accept":"compact"}),
            }),
            SeedEntry {
                integrity: &last,
                size: 4,
                time: 2,
                metadata: json!({"accept":"full"}),
            },
        )
    };
    assert!(publish().unwrap());
    let bucket = bucket_path(cache, key).unwrap();
    let initial = fs::read(&bucket).unwrap();
    let records = bucket_entries(&bucket).unwrap();
    assert_eq!(records.len(), 2);
    assert_eq!(records[0]["integrity"], first.to_string());
    assert_eq!(records[1]["integrity"], last.to_string());
    assert_eq!(
        find(cache, key).unwrap().unwrap()["metadata"]["accept"],
        "full"
    );
    assert!(!publish().unwrap());
    assert_eq!(fs::read(&bucket).unwrap(), initial);
    delete(cache, key, false).unwrap();
    assert!(find(cache, key).unwrap().is_none());
    let tombstone = fs::read(&bucket).unwrap();
    assert!(!publish().unwrap());
    assert_eq!(fs::read(bucket).unwrap(), tombstone);
}

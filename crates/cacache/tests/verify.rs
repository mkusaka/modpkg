//! npm/cacache test/verify.js and test/rm.js. Destructive operations
//! use exclusively owned temporary caches.
use modpkg_cacache::{
    IndexStats, VerifyStats,
    entry_index::{self as index, EntryOptions},
    last_run, last_run_date, put, remove_all, verify_indexed,
};
use serde_json::json;
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};
const KEY: &str = "my-test-key";
const DATA: &[u8] = b"foobarbaz";
fn mock(cache: &Path) -> (String, PathBuf) {
    let hash = modpkg_ssri::from_data(DATA, "sha512").unwrap().to_string();
    modpkg_cacache::write(cache, &modpkg_ssri::Integrity::parse(&hash).unwrap(), DATA).unwrap();
    let entry = index::insert(
        cache,
        KEY,
        Some(&hash),
        EntryOptions {
            metadata: Some(json!({"foo":"bar"})),
            ..Default::default()
        },
    )
    .unwrap()
    .unwrap();
    (hash, PathBuf::from(entry["path"].as_str().unwrap()))
}
#[test]
fn corrupt_and_shadowed() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path();
    let (hash, _) = mock(root);
    let bucket = index::bucket_path(root, KEY).unwrap();
    let original = fs::read(&bucket).unwrap();
    fs::OpenOptions::new()
        .append(true)
        .open(&bucket)
        .unwrap()
        .write_all(b"\n234uhhh")
        .unwrap();
    let stats = verify_indexed(root, |_| true).unwrap();
    assert_eq!(stats.missing_content, 0);
    assert_eq!(stats.total_entries, 1);
    assert_eq!(fs::read(&bucket).unwrap(), original);
    index::insert(
        root,
        KEY,
        Some(&hash),
        EntryOptions {
            metadata: Some(json!("meh")),
            time: Some(100),
            size: None,
        },
    )
    .unwrap();
    let latest = index::find(root, KEY).unwrap().unwrap();
    let stats = verify_indexed(root, |_| true).unwrap();
    assert_eq!(stats.missing_content, 0);
    assert_eq!(stats.total_entries, 1);
    assert_eq!(
        index::bucket_entries(&bucket).unwrap(),
        vec![latest.clone()]
    );
    let raw = latest.to_string();
    let checksum = modpkg_ssri::from_data(raw.as_bytes(), "sha1")
        .unwrap()
        .hex_digest();
    assert_eq!(
        fs::read_to_string(bucket).unwrap(),
        format!("\n{checksum}\t{raw}")
    );
}
#[test]
fn preserve_size_time_and_filter() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path();
    let (hash, _) = mock(root);
    for (tail, size) in [("aaa", 20), ("bbb", 30)] {
        index::insert(
            root,
            &format!("{KEY}{tail}"),
            Some(&hash),
            EntryOptions {
                size: Some(size),
                metadata: Some(json!(tail)),
                time: Some(42),
            },
        )
        .unwrap();
    }
    let mut entries = index::ls(root).unwrap();
    let stats = verify_indexed(root, |_| true).unwrap();
    assert_eq!(
        (
            stats.content.verified_content,
            stats.rejected_entries,
            stats.total_entries
        ),
        (1, 0, 3)
    );
    assert_eq!(index::ls(root).unwrap(), entries);
    let stats =
        verify_indexed(root, |v| v["key"].as_str().unwrap().len() == KEY.len() + 3).unwrap();
    assert_eq!(
        (
            stats.content.verified_content,
            stats.rejected_entries,
            stats.total_entries
        ),
        (1, 1, 2)
    );
    entries.remove(KEY);
    assert_eq!(index::ls(root).unwrap(), entries);
}
// npm/cacache v21.0.1 test/verify.js "accepts function for custom user
// filtering of index entries", extended to formatEntry's derived path.
#[test]
fn verification_filter_sees_the_public_path_without_persisting_it() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let (_, path) = mock(root);
    let info = index::info(root, KEY).unwrap().unwrap();
    let stats = verify_indexed(root, |entry| {
        assert_eq!(entry, &info);
        entry["path"].as_str() == path.to_str()
    })
    .unwrap();
    assert_eq!(stats.total_entries, 1);
    assert_eq!(stats.content.verified_content, 1);
    assert_eq!(fs::read(path).unwrap(), DATA);
    let stored = index::find(root, KEY).unwrap().unwrap();
    assert!(stored.get("path").is_none());
    assert_eq!(stored["metadata"], json!({"foo":"bar"}));
}

// npm/cacache v21.0.1 lib/verify.js garbageCollect and rebuildIndex
// make separate filter decisions. Only the rebuild contributes rejections.
#[test]
fn verify_filters_content_and_index_in_separate_passes() {
    for keep_content in [true, false] {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let (_, path) = mock(root);
        let calls = std::cell::Cell::new(0);
        let stats = verify_indexed(root, |entry| {
            assert_eq!(entry["path"].as_str(), path.to_str());
            let pass = calls.get();
            calls.set(pass + 1);
            [keep_content, !keep_content][pass]
        })
        .unwrap();
        assert_eq!(calls.get(), 2);
        assert_eq!(path.exists(), keep_content);
        assert_eq!(stats.total_entries, 0);
        assert_eq!(stats.rejected_entries, 1);
        assert_eq!(stats.missing_content, u64::from(!keep_content));
        assert!(index::find(root, KEY).unwrap().is_none());
    }
}

// npm/cacache v21.0.1 lib/entry-index.js formatEntry hides a
// falsy digest from both verify.js scans, shadowing the earlier record.
#[test]
fn empty_digest_tombstones_do_not_count_as_missing_content() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let (_, path) = mock(root);
    let deleted = index::insert(root, KEY, Some(""), EntryOptions::default()).unwrap();
    assert!(deleted.is_none());
    assert!(index::ls(root).unwrap().is_empty());
    let stats = verify_indexed(root, |_| panic!("unexpected live record")).unwrap();
    assert_eq!(stats.reclaimed_count, 1);
    assert_eq!(stats.missing_content, 0);
    assert_eq!(stats.rejected_entries, 0);
    assert_eq!(stats.total_entries, 0);
    assert!(!path.exists());
}

#[test]
fn bad_or_missing() {
    for corrupt in [true, false] {
        let d = tempfile::tempdir().unwrap();
        let root = d.path();
        let (_, path) = mock(root);
        if corrupt {
            fs::write(&path, &DATA[..8]).unwrap();
        } else {
            fs::remove_file(&path).unwrap();
        }
        let stats = verify_indexed(root, |_| true).unwrap();
        let n = u64::from(corrupt);
        assert_eq!(
            stats,
            IndexStats {
                content: VerifyStats {
                    reclaimed_size: 8 * n,
                    bad_content_count: n,
                    ..Default::default()
                },
                reclaimed_count: n,
                rejected_entries: 1,
                missing_content: 1,
                total_entries: 0
            }
        );
        assert!(!path.exists());
        assert!(index::find(root, KEY).unwrap().is_none());
    }
}
#[test]
fn garbage_and_tmp() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path();
    let (_, path) = mock(root);
    index::delete(root, KEY, true).unwrap();
    fs::create_dir_all(root.join("tmp")).unwrap();
    fs::write(root.join("tmp/x"), "").unwrap();
    fs::write(root.join("y"), "").unwrap();
    let stats = verify_indexed(root, |_| true).unwrap();
    assert_eq!(
        stats,
        IndexStats {
            content: VerifyStats {
                reclaimed_size: 9,
                ..Default::default()
            },
            reclaimed_count: 1,
            ..Default::default()
        }
    );
    assert!(!path.exists());
    assert!(!root.join("tmp/x").exists());
    assert!(root.join("y").is_file());
}
#[test]
fn verification_time() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path();
    verify_indexed(root, |_| true).unwrap();
    let time = last_run(root).unwrap();
    assert!(time > 0);
    assert_eq!(
        fs::read_to_string(root.join("_lastverified")).unwrap(),
        time.to_string()
    );
}
// npm/cacache v21.0.1 test/verify.js "writes a file with last verification
// time" and lib/verify.js lastRun's conversion of the marker text.
#[test]
fn verification_marker_uses_javascript_date_coercion() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let marker = root.join("_lastverified");
    for (text, expected) in [
        ("", 0),
        (" \t\r\n", 0),
        ("\u{feff}42", 42),
        ("1.7e12", 1_700_000_000_000),
        ("100.75", 100),
        ("-0.5", 0),
        ("0x1234", 4660),
        ("0o17", 15),
        ("0b101", 5),
    ] {
        fs::write(&marker, text).unwrap();
        assert_eq!(last_run(root).unwrap(), expected, "{text:?}");
    }
    for text in ["\u{85}42", "0x+1", "NaN", "8640000000000001", "-1"] {
        fs::write(&marker, text).unwrap();
        let error = last_run(root).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
    }
}

// npm/cacache v21.0.1 lib/verify.js constructs new Date(+data).
// The Invalid Date result differs from a missing marker on disk.
#[test]
fn verification_dates_distinguish_invalid_markers_from_failed_reads() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let missing = last_run_date(root).unwrap_err();
    assert_eq!(missing.kind(), std::io::ErrorKind::NotFound);
    let marker = root.join("_lastverified");
    for (text, expected) in [
        ("-1.9", Some(-1)),
        ("-8640000000000000", Some(-8_640_000_000_000_000)),
        ("8640000000000000", Some(8_640_000_000_000_000)),
        ("-8640000000000001", None),
        ("NaN", None),
        ("Infinity", None),
    ] {
        fs::write(&marker, text).unwrap();
        assert_eq!(last_run_date(root).unwrap(), expected, "{text}");
    }
    fs::write(&marker, [0xff]).unwrap();
    assert_eq!(last_run_date(root).unwrap(), None);
    assert!(last_run(root).is_err());
}

#[test]
fn collisions() {
    for keep in [true, false] {
        let d = tempfile::tempdir().unwrap();
        let root = d.path();
        let (hash, _) = mock(root);
        index::insert(root, "foo", Some(&hash), Default::default()).unwrap();
        // Simulate a shared bucket without altering the key hash implementation.
        let first = index::bucket_path(root, KEY).unwrap();
        let second = index::bucket_path(root, "foo").unwrap();
        fs::OpenOptions::new()
            .append(true)
            .open(&first)
            .unwrap()
            .write_all(&fs::read(&second).unwrap())
            .unwrap();
        fs::remove_file(second).unwrap();
        let stats = verify_indexed(root, |_| keep).unwrap();
        assert_eq!(
            (
                stats.content.verified_content,
                stats.rejected_entries,
                stats.total_entries
            ),
            if keep { (1, 0, 2) } else { (0, 2, 0) }
        );
        assert_eq!(
            index::bucket_entries(&first).unwrap().len(),
            if keep { 2 } else { 0 }
        );
    }
}
#[test]
fn remove_all_preserves_unrelated_entries() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path();
    mock(root);
    fs::create_dir_all(root.join("tmp")).unwrap();
    fs::write(root.join("other.js"), "hi").unwrap();
    let mut expected = fs::read_dir(root)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .filter(|f| f != "content-v2" && f != "index-v5")
        .collect::<Vec<_>>();
    remove_all(root).unwrap();
    let mut found = fs::read_dir(root)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect::<Vec<_>>();
    found.sort();
    expected.sort();
    assert_eq!(found, expected);
    assert!(root.join("tmp").is_dir());
    assert_eq!(fs::read(root.join("other.js")).unwrap(), b"hi");
}
#[test]
fn refuse_mixed_cache() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path();
    let sri = put(root, KEY, DATA, Default::default()).unwrap();
    index::record(root, "https://example.invalid/", &sri, DATA.len()).unwrap();
    assert!(verify_indexed(root, |_| false).is_err());
    assert_eq!(index::get(root, KEY).unwrap(), DATA);
}

//! The npm-compatible append log and create-only public metadata entries.
use super::bucket_path;
use modpkg_ssri::from_data;
use serde_json::{Value, json};
use std::{
    fs,
    io::{Error, ErrorKind, Result, Write},
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(Default)]
pub struct EntryOptions {
    pub time: Option<u64>,
    pub size: Option<u64>,
    pub metadata: Option<Value>,
}

pub(crate) fn line(item: &Value) -> Result<String> {
    use std::fmt::Write as _;

    // Reserve the fixed-width SHA-1 field, then serialize into the final
    // append buffer. The digest covers just the UTF-8 JSON body.
    const HEX_LEN: usize = 40;
    let mut record = String::with_capacity(128);
    record.push('\n');
    record.extend(std::iter::repeat_n('0', HEX_LEN));
    record.push('\t');
    let start = record.len();
    write!(record, "{item}").expect("writing to String cannot fail");
    let hash = from_data(&record.as_bytes()[start..], "sha1")?.hex_digest();
    record.replace_range(1..1 + HEX_LEN, &hash);
    Ok(record)
}

fn append(cache: &Path, key: &str, entry: &Value) -> Result<()> {
    let path = bucket_path(cache, key)?;
    crate::util::mkdir(cache)?;
    crate::util::check_parent(cache, &path, true)?;
    if let Ok(meta) = path.symlink_metadata()
        && !meta.is_file()
    {
        if meta.is_dir() {
            return Err(Error::new(
                ErrorKind::IsADirectory,
                "EISDIR: illegal operation on a directory, open",
            ));
        }
        return Err(Error::new(
            ErrorKind::InvalidData,
            "expected a regular cache bucket",
        ));
    }
    let bytes = line(entry)?;
    fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?
        .write_all(bytes.as_bytes())
}

/// Publish the first entry for a key. Unlike insert(), this can never
/// replace or append to an existing bucket, even an empty one or a tombstone.
pub fn seed(
    cache: &Path,
    key: &str,
    integrity: &modpkg_ssri::Integrity,
    size: usize,
    time: u64,
    metadata: Value,
) -> Result<bool> {
    let path = bucket_path(cache, key)?;
    crate::util::mkdir(cache)?;
    crate::util::check_parent(cache, &path, true)?;
    match path.symlink_metadata() {
        Ok(_) => return Ok(false),
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    let mut item = json!({
        "key": key, "integrity": integrity.to_string(), "time": time, "size": size
    });
    item["metadata"] = metadata;
    let mut tmp = tempfile::NamedTempFile::new_in(crate::util::staging(cache)?)?;
    tmp.write_all(line(&item)?.as_bytes())?;
    match tmp.into_temp_path().persist_noclobber(&path) {
        Ok(()) => Ok(true),
        Err(e) if crate::publication_conflict(&e.error, &path) => Ok(false),
        Err(e) => Err(e.error),
    }
}

pub fn insert(
    cache: &Path,
    key: &str,
    integrity: Option<&str>,
    options: EntryOptions,
) -> Result<Option<Value>> {
    let time = options.time.filter(|n| *n > 0).unwrap_or_else(|| {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64
    });
    let mut entry = json!({"key":key,"integrity":integrity,"time":time});
    // npm serializes multi-hash input through ssri.stringify. Retain the
    // original if the metadata parser would discard any token.
    if let Some(sri) = integrity
        && sri.is_ascii()
        && sri.bytes().any(|b| b.is_ascii_whitespace())
        && let Some(meta) = modpkg_ssri::metadata::Metadata::parse(sri, false)
    {
        let text = meta.stringify(false, " ");
        if text.split_ascii_whitespace().count() == sri.split_ascii_whitespace().count() {
            entry["integrity"] = text.into();
        }
    }
    if let Some(size) = options.size {
        entry["size"] = size.into();
    }
    if let Some(meta) = options.metadata {
        entry["metadata"] = meta;
    }
    let result = append(cache, key, &entry);
    inserted(cache, entry, result)
}

fn inserted(cache: &Path, entry: Value, result: Result<()>) -> Result<Option<Value>> {
    match result {
        Ok(()) if super::has_integrity(&entry) => Ok(Some(super::format_entry(cache, entry))),
        Ok(()) => Ok(None),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

pub fn delete(cache: &Path, key: &str, remove_fully: bool) -> Result<()> {
    if !remove_fully {
        return insert(cache, key, None, Default::default()).map(|_| ());
    }
    let path = bucket_path(cache, key)?;
    if !crate::util::check_parent(cache, &path, false)? {
        return Ok(());
    }
    match fs::remove_file(path) {
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

/// Keep the newest representative of each equivalence class. On disk the
/// entries remain oldest first, while callers receive newest first.
pub fn compact(
    cache: &Path,
    key: &str,
    same: impl Fn(&Value, &Value) -> bool,
    validate: Option<&dyn Fn(&Value) -> bool>,
) -> Result<Vec<Value>> {
    let path = bucket_path(cache, key)?;
    let mut kept = vec![];
    // Decode newest first so a deletion can stop the scan without
    // retaining every superseded version and its metadata.
    let bytes = super::read_bucket(&path)?;
    for record in super::records(&bytes).rev() {
        let entry = record?;
        if let Some(valid) = validate {
            if !valid(&entry) {
                continue;
            }
        } else if entry.get("integrity") == Some(&Value::Null) {
            break;
        }
        // npm prepends retained entries before scanning for a match.
        if !kept.iter().rev().any(|old| same(old, &entry)) {
            kept.push(entry);
        }
    }
    drop(bytes);
    let mut file = tempfile::NamedTempFile::new_in(crate::util::staging(cache)?)?;
    // npm replaces the bucket with one ordered log. Coalesce the small
    // records and propagate flush failures before publishing the file.
    {
        let mut writer = std::io::BufWriter::new(&mut file);
        if kept.is_empty() {
            writer.write_all(b"\n")?;
        }
        for item in kept.iter().rev() {
            writer.write_all(line(item)?.as_bytes())?;
        }
        writer.flush()?;
    }
    crate::util::check_parent(cache, &path, true)?;
    file.persist(path)?;
    Ok(kept
        .into_iter()
        .map(|entry| super::format_entry(cache, entry))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entry_index::bucket_entries;

    // npm/cacache v21.0.1 lib/entry-index.js compact: validateEntry
    // replaces the default null-integrity barrier, even if it rejects it.
    #[test]
    fn compaction_honors_the_tombstone_unless_validation_is_explicit() {
        let tmp = tempfile::tempdir().unwrap();
        let cache = tmp.path();
        let pin = from_data(b"data", "sha512").unwrap().to_string();
        for key in ["default", "custom"] {
            for time in 1..=3 {
                let options = EntryOptions {
                    time: Some(time),
                    ..Default::default()
                };
                let sri = (time != 2).then_some(pin.as_str());
                insert(cache, key, sri, options).unwrap();
            }
            let valid = |entry: &Value| entry["integrity"].is_string();
            let validate: Option<&dyn Fn(&Value) -> bool> = match key {
                "custom" => Some(&valid),
                _ => None,
            };
            let kept = compact(cache, key, |_, _| false, validate).unwrap();
            let disk = bucket_entries(&bucket_path(cache, key).unwrap()).unwrap();
            let expected = if key == "custom" { 2 } else { 1 };
            assert_eq!(kept.len(), expected);
            assert_eq!(disk.len(), expected);
            assert_eq!(kept[0]["time"], 3);
            assert_eq!(disk[expected - 1]["time"], 3);
            if key == "custom" {
                assert_eq!(kept[1]["time"], 1);
                assert_eq!(disk[0]["time"], 1);
            }
        }
    }

    // npm/cacache v21.0.1 lib/entry-index.js compact writes a leading
    // newline even when all records were removed.
    #[test]
    fn compacted_log_preserves_large_records_and_empty_bucket_framing() {
        let tmp = tempfile::tempdir().unwrap();
        let cache = tmp.path();
        let key = "buffered";
        let pin = from_data(b"data", "sha512").unwrap().to_string();
        let large = "x".repeat(32 * 1024);
        for text in ["before", large.as_str(), "after"] {
            let options = EntryOptions {
                metadata: Some(json!({"text":text})),
                ..Default::default()
            };
            insert(cache, key, Some(&pin), options).unwrap();
        }
        let path = bucket_path(cache, key).unwrap();
        let original = fs::read(&path).unwrap();
        let kept = compact(cache, key, |_, _| false, None).unwrap();
        assert_eq!(kept.len(), 3);
        assert_eq!(kept[1]["metadata"]["text"], large);
        assert_eq!(fs::read(&path).unwrap(), original);
        let empty = compact(cache, key, |_, _| false, Some(&|_| false)).unwrap();
        assert!(empty.is_empty());
        assert_eq!(fs::read(path).unwrap(), b"\n");
    }

    // Extend npm/cacache v21.0.1 test/entry-index.js:42-61.
    #[test]
    fn compact_compares_retained_entries_oldest_first() {
        use std::cell::RefCell;

        let tmp = tempfile::tempdir().unwrap();
        let cache = tmp.path();
        let key = "my-test-key";
        let sri = from_data(b"foobarbaz", "sha512").unwrap().to_string();
        for (time, rev) in [(1, 1), (2, 2), (3, 2), (4, 1)] {
            let options = EntryOptions {
                time: Some(time),
                metadata: Some(json!({"rev": rev})),
                ..Default::default()
            };
            insert(cache, key, Some(&sri), options).unwrap();
        }
        let calls = RefCell::new(Vec::new());
        let same = |old: &Value, entry: &Value| {
            let a = old["time"].as_u64().unwrap();
            let b = entry["time"].as_u64().unwrap();
            calls.borrow_mut().push((a, b));
            old["metadata"]["rev"] == entry["metadata"]["rev"]
        };
        let kept = compact(cache, key, same, None).unwrap();
        assert_eq!(calls.into_inner(), [(4, 3), (3, 2), (3, 1), (4, 1)]);
        assert_eq!(kept.len(), 2);
        assert_eq!(kept[0]["time"], 4);
        assert_eq!(kept[1]["time"], 3);
        let disk = bucket_entries(&bucket_path(cache, key).unwrap()).unwrap();
        assert_eq!(disk.len(), 2);
        assert_eq!(disk[0]["time"], 3);
        assert_eq!(disk[1]["time"], 4);
    }

    // npm/cacache v21.0.1 lib/entry-index.js hashEntry(JSON.stringify(entry))
    // hashes escaped control characters and unescaped UTF-8 in insertion order.
    #[test]
    fn append_frame_matches_the_npm_utf8_record() {
        let entry = json!({"key":"倉庫","metadata":"first\nsecond\tend"});
        let expected = concat!(
            "\n2bc70ba5976a539e5d64da5f530676d8e27e21c9\t",
            r#"{"key":"倉庫","metadata":"first\nsecond\tend"}"#
        );
        assert_eq!(line(&entry).unwrap(), expected);
    }

    // npm/cacache v21.0.1 lib/entry-index.js insert: the serialized
    // bucket puts time before size, unlike the public formatEntry view.
    #[test]
    fn seeded_bucket_matches_an_insert_with_the_same_metadata() {
        let a = tempfile::tempdir().unwrap();
        let b = tempfile::tempdir().unwrap();
        let key = "demo";
        let sri = from_data(b"example", "sha512").unwrap().to_string();
        let pin = modpkg_ssri::Integrity::parse(&sri).unwrap();
        let meta = json!({"test":true,"headers":{"z":"value","a":[null,42]}});
        assert!(seed(a.path(), key, &pin, 7, 1234, meta.clone()).unwrap());
        let options = EntryOptions {
            time: Some(1234),
            size: Some(7),
            metadata: Some(meta),
        };
        insert(b.path(), key, Some(&sri), options).unwrap();
        let bucket = bucket_path(a.path(), key).unwrap();
        let expected = bucket_path(b.path(), key).unwrap();
        assert_eq!(fs::read(&bucket).unwrap(), fs::read(expected).unwrap());
        let records = bucket_entries(&bucket).unwrap();
        let headers = &records[0]["metadata"]["headers"];
        assert_eq!(headers.to_string(), r#"{"z":"value","a":[null,42]}"#);
        let keys = records[0].as_object().unwrap().keys().map(String::as_str);
        let order = ["key", "integrity", "time", "size", "metadata"];
        assert_eq!(keys.collect::<Vec<_>>(), order);
    }

    #[test]
    fn concurrent_seeds_publish_only_the_winning_record() {
        use std::{sync::Barrier, thread};
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let key = "make-fetch-happen:request-cache:https://registry.example/demo";
        let body = b"example";
        let digest = from_data(body, "sha512").unwrap();
        let pin = modpkg_ssri::Integrity::parse(&digest.to_string()).unwrap();
        crate::write(root, &pin, body).unwrap();
        let gate = Barrier::new(4);
        let publish = |id| {
            gate.wait();
            seed(root, key, &pin, body.len(), id, json!({"writer":id}))
                .unwrap()
                .then_some(id)
        };
        let winners = thread::scope(|scope| {
            let handles = (1..=4)
                .map(|id| scope.spawn(move || publish(id)))
                .collect::<Vec<_>>();
            handles
                .into_iter()
                .filter_map(|worker| worker.join().unwrap())
                .collect::<Vec<_>>()
        });
        assert_eq!(winners.len(), 1);
        let path = bucket_path(root, key).unwrap();
        let records = bucket_entries(&path).unwrap();
        assert_eq!(records.len(), 1);
        assert_eq!(records[0]["time"], winners[0]);
        assert_eq!(records[0]["metadata"]["writer"], winners[0]);
        assert_eq!(
            fs::read_to_string(path).unwrap(),
            line(&records[0]).unwrap()
        );
    }

    // ssri v14.0.0 test/stringify.js, "serialized plain strings into a
    // valid parsed version", via cacache v21.0.1 entry-index.insert.
    #[test]
    fn insert_normalizes_integrity_before_appending() {
        let tmp = tempfile::tempdir().unwrap();
        let cache = tmp.path();
        let spaced = " \tsha512-foo?bar    \n\n\nsha1-nope\r";
        for (raw, expected) in [
            (spaced, "sha512-foo?bar sha1-nope"),
            ("sha1-a sha512-b sha1-c", "sha1-a sha1-c sha512-b"),
            ("invalid sha512-b", "invalid sha512-b"),
        ] {
            let entry = insert(cache, "key", Some(raw), EntryOptions::default())
                .unwrap()
                .unwrap();
            assert_eq!(entry["integrity"], expected);
            let records = bucket_entries(&bucket_path(cache, "key").unwrap()).unwrap();
            assert_eq!(records.last().unwrap()["integrity"], expected);
        }
    }

    // npm/cacache v21.0.1 lib/entry-index.js insert and del use
    // appendFile for both ordinary records and deletion markers.
    #[test]
    fn a_directory_rejects_appends_and_tombstones_without_removing_data() {
        let tmp = tempfile::tempdir().unwrap();
        let cache = tmp.path();
        let bucket = bucket_path(cache, "demo").unwrap();
        fs::create_dir_all(&bucket).unwrap();
        let marker = bucket.join("keep");
        fs::write(&marker, "unchanged").unwrap();
        let pin = from_data(b"demo", "sha512").unwrap().to_string();
        let result = insert(cache, "demo", Some(&pin), EntryOptions::default());
        let deletion = delete(cache, "demo", false);
        for error in [result.unwrap_err(), deletion.unwrap_err()] {
            assert_eq!(error.kind(), ErrorKind::IsADirectory);
            assert!(error.to_string().ends_with("directory, open"));
        }
        assert_eq!(fs::read_to_string(marker).unwrap(), "unchanged");
    }

    #[test]
    fn ignore_missing_bucket_on_append() {
        let entry = json!({"key":"a","integrity":"sha1-foo"});
        let cache = Path::new("fixture");
        assert!(
            inserted(cache, entry.clone(), Err(ErrorKind::NotFound.into()))
                .unwrap()
                .is_none()
        );
        assert_eq!(
            inserted(cache, entry, Err(ErrorKind::PermissionDenied.into()))
                .unwrap_err()
                .kind(),
            ErrorKind::PermissionDenied
        );
    }
}

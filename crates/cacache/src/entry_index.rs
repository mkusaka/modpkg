//! Reads npm/cacache lib/entry-index.js index-v5 buckets. Public records
//! normally live separately. A public full-document response may seed a new bucket.
mod write;
use modpkg_ssri::{Integrity, from_data};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs,
    io::{self, Error, ErrorKind, Read, Result, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};
pub(crate) use write::{line, normalize_integrity};
pub use write::{EntryOptions, compact, delete, insert, seed};
pub const HTTP_KEY: &str = "make-fetch-happen:request-cache:";

pub(super) fn now_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

fn bucket(cache: &Path, index: &str, key: &str) -> Result<PathBuf> {
    let hex = from_data(key.as_bytes(), "sha256")?.hex_digest();
    Ok(index_path(cache, index, &hex))
}

fn index_path(cache: &Path, index: &str, hex: &str) -> PathBuf {
    let capacity = cache.as_os_str().len() + index.len() + hex.len() + 4;
    let mut path = PathBuf::with_capacity(capacity);
    path.push(cache);
    path.push(index);
    path.push(&hex[..2]);
    path.push(&hex[2..4]);
    path.push(&hex[4..]);
    path
}

// Both indexes use npm's bucket layout. Hash the lookup key only once,
// and construct the fallback pathname only when the first lookup misses.
fn paths_for<'a>(cache: &'a Path, key: &str) -> Result<impl Iterator<Item = PathBuf> + use<'a>> {
    let hex = from_data(key.as_bytes(), "sha256")?.hex_digest();
    Ok(["mod-index-v1", "index-v5"]
        .into_iter()
        .map(move |index| index_path(cache, index, &hex)))
}

pub fn bucket_path(cache: &Path, key: &str) -> Result<PathBuf> {
    bucket(cache, "index-v5", key)
}

fn directory_error() -> Error {
    Error::new(
        ErrorKind::IsADirectory,
        "EISDIR: illegal operation on a directory, read",
    )
}

fn bucket_error(path: &Path, error: Error) -> Error {
    // Windows may fail at open rather than read. Only inspect the
    // pathname on access errors, never on ordinary cache misses.
    if error.kind() == ErrorKind::IsADirectory
        || (cfg!(windows)
            && error.kind() == ErrorKind::PermissionDenied
            && path.symlink_metadata().is_ok_and(|meta| meta.is_dir()))
    {
        directory_error()
    } else {
        error
    }
}

fn read_bucket(path: &Path) -> Result<Vec<u8>> {
    fs::read(path).map_err(|error| bucket_error(path, error))
}

fn existing_bucket(path: &Path) -> Result<Vec<u8>> {
    match read_bucket(path) {
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(vec![]),
        result => result,
    }
}

fn parse_record(line: &[u8]) -> Result<Option<Value>> {
    // npm/cacache _bucketEntries hashes and parses only pieces[1].
    // A tab escaped by JSON stays inside the hashed field.
    let mut fields = line.split(|b| *b == b'\t');
    let (Some(hash), Some(body)) = (fields.next(), fields.next()) else {
        return Ok(None);
    };
    if hash.len() != 40
        || body.is_empty()
        || from_data(body, "sha1")?.hex_digest().as_bytes() != hash
    {
        return Ok(None);
    }
    Ok(serde_json::from_slice::<Value>(body)
        .ok()
        .filter(|entry| entry["key"].is_string()))
}

// Listing only needs the live entry per key. Decode one record at a
// time instead of retaining every historical JSON object in the bucket.
fn records(data: &[u8]) -> impl DoubleEndedIterator<Item = Result<Value>> + '_ {
    data.split(|b| *b == b'\n')
        .filter_map(|line| parse_record(line).transpose())
}

pub fn bucket_entries(path: &Path) -> Result<Vec<Value>> {
    records(&read_bucket(path)?).collect()
}

fn latest(path: &Path, key: &str) -> Result<Option<Value>> {
    let mut file = match fs::File::open(path) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(bucket_error(path, e)),
        Ok(file) => file,
    };
    let meta = file.metadata()?;
    if meta.is_dir() {
        return Err(directory_error());
    }
    latest_in(&mut file, meta.len(), key)
}

const BUCKET_TAIL: usize = 64 * 1024;

fn latest_in(file: &mut (impl Read + Seek), len: u64, key: &str) -> Result<Option<Value>> {
    // Appended records normally supersede everything before them. Start
    // at the last chunk and only trust records after a complete delimiter.
    let start = len.saturating_sub(BUCKET_TAIL as u64);
    let mut data = Vec::with_capacity((len - start) as usize);
    if start != 0 {
        file.seek(SeekFrom::Start(start))?;
        file.read_to_end(&mut data)?;
        if let Some(split) = data.iter().position(|&b| b == b'\n')
            && let Some(entry) = latest_record(&data[split + 1..], key)?
        {
            return Ok(Some(entry));
        }
        // A record can exceed the window, or the tail can contain only
        // unrelated or incomplete entries. Retry on the same open handle.
        file.rewind()?;
        data.clear();
    }
    file.read_to_end(&mut data)?;
    latest_record(&data, key)
}

fn latest_record(data: &[u8], key: &str) -> Result<Option<Value>> {
    // find() only needs the last valid matching record, including a
    // tombstone. Avoid decoding superseded versions of the same entry.
    for record in records(data).rev() {
        let entry = record?;
        if entry["key"] == key {
            return Ok(Some(entry));
        }
    }
    Ok(None)
}

// cacache formatEntry hides both null and empty integrity strings.
// Compaction separately treats only a literal null as a deletion barrier.
pub(super) fn has_integrity(entry: &Value) -> bool {
    entry["integrity"].as_str().is_some_and(|s| !s.is_empty())
}

pub fn find(cache: &Path, key: &str) -> Result<Option<Value>> {
    for path in paths_for(cache, key)? {
        if let Some(item) = latest(&path, key)? {
            return Ok(has_integrity(&item).then_some(item));
        }
    }
    Ok(None)
}

/// Read an HTTP cache entry, including npm's index when npm's cache
/// maintenance removed content referenced only by mod's private index.
/// A tombstone, rejected metadata, or corrupt content is authoritative.
pub fn read_http(cache: &Path, url: &str, accept: impl Fn(&Value) -> bool) -> Result<Vec<u8>> {
    let key = format!("{HTTP_KEY}{url}");
    for path in paths_for(cache, &key)? {
        let Some(item) = latest(&path, &key)? else {
            continue;
        };
        if !has_integrity(&item) || !accept(&item["metadata"]) {
            break;
        }
        match read_entry(cache, &item) {
            Err(e) if e.kind() == ErrorKind::NotFound => continue,
            result => return result,
        }
    }
    Err(Error::new(ErrorKind::NotFound, "ENOTCACHED"))
}

pub fn get(cache: &Path, key: &str) -> Result<Vec<u8>> {
    get_with_size(cache, key, None)
}

pub fn get_with_size(cache: &Path, key: &str, size: Option<u64>) -> Result<Vec<u8>> {
    let item = find(cache, key)?.ok_or_else(|| Error::new(ErrorKind::NotFound, "ENOTCACHED"))?;
    read_entry_with_size(cache, &item, size)
}
pub fn copy(cache: &Path, key: &str, dest: &Path) -> Result<Value> {
    let item = info(cache, key)?.ok_or_else(|| Error::new(ErrorKind::NotFound, "ENOTCACHED"))?;
    let sri = Integrity::parse(item["integrity"].as_str().unwrap())?;
    crate::content::read::copy_with_size(cache, &sri, dest, item["size"].as_u64())?;
    Ok(item)
}

/// npm/cacache get.copy returns basic metadata only. Use entry_index::copy
/// for the full index view including the derived cache path.
pub fn copy_by_key(cache: &Path, key: &str, dest: &Path) -> Result<Value> {
    let entry = copy(cache, key, dest)?;
    Ok(public_fields(entry, ["metadata", "size", "integrity"]))
}

pub fn read_entry(cache: &Path, item: &Value) -> Result<Vec<u8>> {
    read_entry_with_size(cache, item, None)
}

pub(crate) fn read_entry_with_size(
    cache: &Path,
    item: &Value,
    size: Option<u64>,
) -> Result<Vec<u8>> {
    let sri = Integrity::parse(
        item["integrity"]
            .as_str()
            .ok_or_else(|| Error::new(ErrorKind::InvalidData, "EINTEGRITY"))?,
    )?;
    if size.is_some() {
        crate::read_with_size(cache, &sri, size)
    } else {
        crate::content::read::read_checked(cache, &sri, item["size"].as_u64())
    }
}

fn scan(dir: &Path, depth: usize, items: &mut BTreeMap<String, Value>) -> Result<()> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(err) => return Err(err),
    };
    for child in entries {
        let entry = child?;
        let kind = entry.file_type()?;
        if kind.is_dir() {
            // Only the first two levels use readdirOrEmpty. lsStream
            // reads a leaf as a file and propagates EISDIR on all hosts.
            if depth == 2 {
                return Err(directory_error());
            }
            scan(&entry.path(), depth + 1, items)?;
            continue;
        }
        if depth != 2 || !kind.is_file() {
            continue;
        }
        let data = existing_bucket(&entry.path())?;
        // npm's lsStream keeps only the final record for each key. A
        // normal bucket is a single run of the same key, so update the
        // global map once per run, including runs ending in a tombstone.
        let mut records = records(&data).peekable();
        while let Some(record) = records.next() {
            let item = record?;
            let key = item["key"].as_str().unwrap();
            if let Some(Ok(next)) = records.peek()
                && next["key"] == key
            {
                continue;
            }
            if has_integrity(&item) {
                items.insert(key.to_owned(), item);
            } else {
                items.remove(key);
            }
        }
    }
    Ok(())
}
pub fn ls(cache: &Path) -> Result<BTreeMap<String, Value>> {
    let mut items = BTreeMap::new();
    for index in ["index-v5", "mod-index-v1"] {
        let path = cache.join(index);
        match path.symlink_metadata() {
            Err(e) if e.kind() == ErrorKind::NotFound => continue,
            Err(e) => return Err(e),
            Ok(meta) if !meta.is_dir() => continue,
            Ok(_) => scan(&path, 0, &mut items)?,
        }
    }
    Ok(items)
}
/// Remove the mod-specific pointer for a previously recorded request.
pub fn delete_record(cache: &Path, key: &str) -> Result<()> {
    let path = bucket(cache, "mod-index-v1", key)?;
    if !crate::util::check_parent(cache, &path, false)? {
        return Ok(());
    }
    match fs::remove_file(path) {
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

/// Index already verified content for an explicit public request.
pub fn record(cache: &Path, url: &str, integrity: &Integrity, size: usize) -> Result<()> {
    let key = format!("{HTTP_KEY}{url}");
    let path = bucket(cache, "mod-index-v1", &key)?;
    let data =
        json!({"key":key,"integrity":integrity.to_string(),"size":size,"metadata":{"url":url}});
    crate::util::mkdir(cache)?;
    let dir = path.parent().unwrap();
    crate::util::check_parent(cache, &path, true)?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    tmp.write_all(write::line(&data)?.as_bytes())?;
    tmp.persist(path)?;
    Ok(())
}

/// Project a display path from npm's index metadata. Never trust this field
/// for I/O: read_entry independently validates the SRI and derives its path.
pub(super) fn format_entry(cache: &Path, mut entry: Value) -> Value {
    use modpkg_ssri::metadata::Entry;
    // Never return a path supplied by the index. Derive it from integrity.
    entry.as_object_mut().unwrap().swap_remove("path");
    if let Some(sri) = entry["integrity"]
        .as_str()
        .and_then(|s| Integrity::parse(s).ok())
    {
        entry["path"] = crate::content_path(cache, sri.preferred())
            .to_string_lossy()
            .into_owned()
            .into();
    } else if let Some(sri) = entry["integrity"].as_str()
        && let Some((algorithm, tail)) = sri.split_once('-')
        && !algorithm.is_empty()
        && algorithm.bytes().all(|b| b.is_ascii_alphanumeric())
        && let Ok(hex) = (Entry {
            algorithm,
            digest: tail.split('?').next().unwrap(),
            ..Default::default()
        })
        .hex_digest()
        && hex.len() > 4
    {
        let path = cache
            .join("content-v2")
            .join(algorithm)
            .join(&hex[..2])
            .join(&hex[2..4])
            .join(&hex[4..]);
        entry["path"] = path.to_string_lossy().into_owned().into();
    }
    // formatEntry constructs a new object in this order even if a
    // compacted bucket was written by a different client.
    let keys = ["key", "integrity", "path", "size", "time", "metadata"];
    public_fields(entry, keys)
}

pub(super) fn public_fields<const N: usize>(mut entry: Value, keys: [&str; N]) -> Value {
    let fields = entry.as_object_mut().unwrap();
    // At most six known fields. Move them through a fixed-size array,
    // then reuse the index object's storage for the public view.
    let ordered = keys.map(|key| fields.swap_remove_entry(key));
    fields.clear();
    fields.extend(ordered.into_iter().flatten());
    entry
}

/// npm's get.info view of a cache entry. find() retains the raw metadata
/// used by the registry transport.
pub fn info(cache: &Path, key: &str) -> Result<Option<Value>> {
    Ok(find(cache, key)?.map(|item| format_entry(cache, item)))
}

pub fn listing(cache: &Path) -> Result<impl Iterator<Item = Value> + use<'_>> {
    Ok(ls(cache)?
        .into_values()
        .map(|item| format_entry(cache, item)))
}

#[cfg(test)]
mod test {
    use super::*;
    // npm/cli 7acc3775 cacache/lib/get.js copy projects only present
    // metadata fields in declaration order, including explicit nulls.
    #[test]
    fn copy_fields_distinguish_absent_metadata_from_null() {
        let keys = ["metadata", "size", "integrity"];
        let raw = json!({"other":0,"integrity":"sri","size":3,"metadata":null});
        let copy = public_fields(raw, keys);
        let expected = r#"{"metadata":null,"size":3,"integrity":"sri"}"#;
        assert_eq!(copy.to_string(), expected);
        let raw = json!({"time":123,"integrity":"sri","path":"unused"});
        assert_eq!(
            public_fields(raw, keys).to_string(),
            r#"{"integrity":"sri"}"#
        );
    }

    // npm/cli 7acc3775 cacache/lib/entry-index.js lsStream reduces
    // each bucket by key before formatting the last entry.
    #[test]
    fn listing_coalesces_runs_without_losing_reinsertions() {
        let tmp = tempfile::tempdir().unwrap();
        let cache = tmp.path();
        let bucket = bucket_path(cache, "a").unwrap();
        fs::create_dir_all(bucket.parent().unwrap()).unwrap();
        let mut log = String::new();
        for (time, key) in ["a", "a", "b", "b", "a", "a", "b"].iter().enumerate() {
            let pin = (!matches!(time, 1 | 6)).then_some("sri");
            let item = json!({"key":key,"time":time,"integrity":pin});
            log.push_str(&line(&item).unwrap());
        }
        fs::write(bucket, log).unwrap();
        let items = ls(cache).unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items["a"]["time"], 5);
    }

    // npm/cacache v21.0.1 test/entry-index.js "compact" and
    // lib/entry-index.js formatEntry, including public property order.
    #[test]
    fn public_entry_views_rebuild_fields_in_npm_order() {
        let root = tempfile::tempdir().unwrap();
        let cache = root.path();
        let pin = from_data(b"content", "sha512").unwrap().to_string();
        let options = EntryOptions {
            size: Some(7),
            time: Some(123),
            metadata: Some(json!({"rev":1})),
        };
        let item = insert(cache, "k", Some(&pin), options).unwrap().unwrap();
        let mut kept = compact(cache, "k", |_, _| true, None).unwrap();
        for view in [
            item,
            kept.pop().unwrap(),
            info(cache, "k").unwrap().unwrap(),
            listing(cache).unwrap().next().unwrap(),
        ] {
            let fields = view.as_object().unwrap();
            let keys = fields.keys().map(String::as_str).collect::<Vec<_>>();
            let expected = ["key", "integrity", "path", "size", "time", "metadata"];
            assert_eq!(keys, expected);
            assert_eq!(view["metadata"]["rev"], 1);
        }
        let raw = json!({"metadata":null,"key":"k","path":"ignored","private":0});
        let clean = format_entry(cache, raw);
        assert_eq!(clean.to_string(), r#"{"key":"k","metadata":null}"#);
    }

    // npm/cacache v21.0.1 lib/entry-index.js find and _bucketEntries.
    #[test]
    fn latest_valid_match_wins_even_with_unrelated_and_incomplete_tail_records() {
        let tmp = tempfile::tempdir().unwrap();
        let cache = tmp.path();
        let pin = from_data(b"content", "sha512").unwrap().to_string();
        let path = bucket_path(cache, "k").unwrap();
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let mut log = String::new();
        for n in 0..100 {
            log.push_str(&line(&json!({"key":"k","integrity":pin,"time":n})).unwrap());
        }
        let other = line(&json!({"key":"another","integrity":pin})).unwrap();
        log.push_str(&other);
        log.push_str("\npartial\t{");
        fs::write(&path, &log).unwrap();
        assert_eq!(find(cache, "k").unwrap().unwrap()["time"], 99);
        assert_eq!(bucket_entries(&path).unwrap().len(), 101);
        let all = ls(cache).unwrap();
        assert_eq!(all.len(), 2);
        assert_eq!(all["k"]["time"], 99);
        assert_eq!(all["another"]["integrity"], pin);

        log.push_str(&line(&json!({"key":"k","integrity":null})).unwrap());
        log.push_str(&other);
        log.push_str("\npartial\t{");
        fs::write(&path, log).unwrap();
        assert!(find(cache, "k").unwrap().is_none());
        assert_eq!(bucket_entries(&path).unwrap().len(), 103);
        let remaining = ls(cache).unwrap();
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining["another"]["integrity"], pin);
    }

    // npm/cacache v21.0.1 lib/entry-index.js bucketPath. The local
    // index shares the suffix, but its tombstones take precedence.
    #[test]
    fn both_indexes_use_one_key_and_preserve_tombstone_precedence() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let key = "test-key";
        let pin = from_data(b"value", "sha512").unwrap().to_string();
        let saved = insert(root, key, Some(&pin), EntryOptions::default()).unwrap();
        assert!(saved.is_some());
        let mut paths = paths_for(root, key).unwrap();
        let private = paths.next().unwrap();
        let public = paths.next().unwrap();
        assert_eq!(public, bucket_path(root, key).unwrap());
        assert!(paths.next().is_none());
        assert!(find(root, key).unwrap().is_some());
        fs::create_dir_all(private.parent().unwrap()).unwrap();
        let tombstone = line(&json!({"key":key,"integrity":null})).unwrap();
        fs::write(private, tombstone).unwrap();
        assert!(find(root, key).unwrap().is_none());
        assert!(!ls(root).unwrap().contains_key(key));
    }

    // npm/cacache v21.0.1 lib/entry-index.js find and test/entry-index.js
    // "find: error on parsing json data", across a partial bucket window.
    #[test]
    fn bucket_tail_reads_skip_history_and_fall_back_for_split_records() {
        struct Counted {
            inner: io::Cursor<Vec<u8>>,
            bytes: usize,
        }
        impl Read for Counted {
            fn read(&mut self, buf: &mut [u8]) -> Result<usize> {
                let count = self.inner.read(buf)?;
                self.bytes += count;
                Ok(count)
            }
        }
        impl Seek for Counted {
            fn seek(&mut self, pos: SeekFrom) -> Result<u64> {
                self.inner.seek(pos)
            }
        }
        let history = "a".repeat(BUCKET_TAIL * 2);
        let first = line(&json!({"key":"k","time":1,"metadata":history})).unwrap();
        let last = line(&json!({"key":"k","time":2,"integrity":null})).unwrap();
        let other = line(&json!({"key":"other","time":3})).unwrap();
        for (tail, time) in [(last.as_str(), 2), ("", 1)] {
            let data = format!("{first}{tail}{other}\npartial\t{{").into_bytes();
            let len = data.len();
            let mut file = Counted {
                inner: io::Cursor::new(data),
                bytes: 0,
            };
            let found = latest_in(&mut file, len as u64, "k").unwrap().unwrap();
            assert_eq!(found["time"], time);
            if time == 2 {
                assert_eq!(file.bytes, BUCKET_TAIL);
                assert!(found["integrity"].is_null());
            } else {
                assert!(file.bytes >= len);
                assert_eq!(found["metadata"], history);
            }
        }
    }

    #[test]
    fn listing_file_errors() {
        let cache = tempfile::tempdir().unwrap();
        let path = cache.path().join("bucket");
        // A bucket may disappear after the directory listing.
        assert!(existing_bucket(&path).unwrap().is_empty());
        let err = bucket_entries(&path).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::NotFound);
        fs::create_dir(&path).unwrap();
        assert_ne!(
            existing_bucket(&path).unwrap_err().kind(),
            ErrorKind::NotFound
        );
    }
    // npm/cli 7acc3775 cacache/lib/entry-index.js lsStream ignores
    // ENOTDIR in readdirOrEmpty but only ENOENT in bucketEntries.
    #[test]
    fn listing_distinguishes_intermediate_files_from_leaf_directories() {
        let tmp = tempfile::tempdir().unwrap();
        let cache = tmp.path();
        let index = cache.join("index-v5");
        fs::create_dir_all(index.join("00/01")).unwrap();
        fs::write(index.join("02"), "").unwrap();
        fs::write(index.join("00/02"), "").unwrap();
        fs::write(index.join("00/01/empty"), "").unwrap();
        assert!(ls(cache).unwrap().is_empty());
        fs::create_dir(index.join("00/01/leaf")).unwrap();
        let error = ls(cache).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::IsADirectory);
        assert!(error.to_string().starts_with("EISDIR:"));
        assert!(listing(cache).is_err());
    }

    // npm/cli 7acc3775 cacache/lib/entry-index.js: find and compact
    // both propagate bucketEntries' directory read failure.
    #[test]
    fn direct_bucket_reads_and_compaction_report_directory_errors() {
        let tmp = tempfile::tempdir().unwrap();
        let cache = tmp.path();
        let path = bucket_path(cache, "demo").unwrap();
        fs::create_dir_all(&path).unwrap();
        for error in [
            bucket_entries(&path).unwrap_err(),
            find(cache, "demo").unwrap_err(),
            compact(cache, "demo", |_, _| true, None).unwrap_err(),
        ] {
            assert_eq!(error.kind(), ErrorKind::IsADirectory);
            assert!(error.to_string().starts_with("EISDIR:"));
        }
        assert!(path.is_dir());
    }

    #[test]
    fn listing_directory_errors() {
        let cache = tempfile::tempdir().unwrap();
        let path = cache.path().join("unexpected-file");
        fs::write(&path, "content").unwrap();
        let err = scan(&path, 0, &mut BTreeMap::new()).unwrap_err();
        assert_ne!(err.kind(), ErrorKind::NotFound);
    }
}

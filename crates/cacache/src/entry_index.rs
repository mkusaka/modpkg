//! Reads npm/cacache lib/entry-index.js index-v5 buckets. Public records
//! normally live separately. A public full-document response may seed a new bucket.
mod write;
use modpkg_ssri::{Integrity, from_data};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs,
    io::{self, Error, ErrorKind, Result, Write},
    path::{Path, PathBuf},
};
pub(crate) use write::line;
pub use write::{EntryOptions, SeedEntry, compact, delete, insert, seed, seed_variants};
pub const HTTP_KEY: &str = "make-fetch-happen:request-cache:";

fn bucket(cache: &Path, index: &str, key: &str) -> Result<PathBuf> {
    let hex = from_data(key.as_bytes(), "sha256")?.hex_digest();
    Ok(cache
        .join(index)
        .join(&hex[..2])
        .join(&hex[2..4])
        .join(&hex[4..]))
}
pub fn bucket_path(cache: &Path, key: &str) -> Result<PathBuf> {
    bucket(cache, "index-v5", key)
}

/// True only if neither HTTP bucket exists. A stale record, unreadable
/// directory or dangling link is not evidence that a response was never cached.
pub fn no_http_record(cache: &Path, url: &str) -> bool {
    let key = format!("{HTTP_KEY}{url}");
    ["mod-index-v1", "index-v5"].into_iter().all(|index| {
        let Ok(path) = bucket(cache, index, &key) else {
            return false;
        };
        match crate::util::check_parent(cache, &path, false) {
            Ok(false) => true,
            Ok(true) => path
                .symlink_metadata()
                .is_err_and(|e| e.kind() == ErrorKind::NotFound),
            Err(_) => false,
        }
    })
}

fn existing_entries(path: &Path) -> Result<Vec<Value>> {
    match bucket_entries(path) {
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(vec![]),
        result => result,
    }
}

pub fn bucket_entries(path: &Path) -> Result<Vec<Value>> {
    let data = fs::read(path)?;
    let mut entries = vec![];
    for line in data.split(|b| *b == b'\n') {
        // npm/cacache _bucketEntries hashes and parses only pieces[1].
        // A tab escaped by JSON stays inside the hashed field.
        let mut fields = line.split(|b| *b == b'\t');
        let (Some(hash), Some(body)) = (fields.next(), fields.next()) else {
            continue;
        };
        if hash.len() != 40
            || body.is_empty()
            || from_data(body, "sha1")?.hex_digest().as_bytes() != hash
        {
            continue;
        }
        if let Ok(entry) = serde_json::from_slice::<Value>(body)
            && entry["key"].is_string()
        {
            entries.push(entry);
        }
    }
    Ok(entries)
}

fn latest(cache: &Path, index: &str, key: &str) -> Result<Option<Value>> {
    let path = bucket(cache, index, key)?;
    Ok(existing_entries(&path)?
        .into_iter()
        .rev()
        .find(|e| e["key"] == key))
}

// cacache formatEntry hides both null and empty integrity strings.
// Compaction separately treats only a literal null as a deletion barrier.
fn has_integrity(entry: &Value) -> bool {
    entry["integrity"].as_str().is_some_and(|s| !s.is_empty())
}

pub fn find(cache: &Path, key: &str) -> Result<Option<Value>> {
    for index in ["mod-index-v1", "index-v5"] {
        if let Some(item) = latest(cache, index, key)? {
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
    for index in ["mod-index-v1", "index-v5"] {
        let Some(item) = latest(cache, index, &key)? else {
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
    let item = find(cache, key)?.ok_or_else(|| Error::new(ErrorKind::NotFound, "ENOTCACHED"))?;
    read_entry(cache, &item)
}
pub fn copy(cache: &Path, key: &str, dest: &Path) -> Result<Value> {
    let item = info(cache, key)?.ok_or_else(|| Error::new(ErrorKind::NotFound, "ENOTCACHED"))?;
    let sri = Integrity::parse(item["integrity"].as_str().unwrap())?;
    crate::content::read::copy_with_size(cache, &sri, dest, item["size"].as_u64())?;
    Ok(item)
}

pub fn read_entry(cache: &Path, item: &Value) -> Result<Vec<u8>> {
    let sri = Integrity::parse(
        item["integrity"]
            .as_str()
            .ok_or_else(|| Error::new(ErrorKind::InvalidData, "EINTEGRITY"))?,
    )?;
    crate::read_with_size(cache, &sri, item["size"].as_u64())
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
        if depth < 2 && kind.is_dir() {
            scan(&entry.path(), depth + 1, items)?;
        }
        if depth != 2 || !kind.is_file() {
            continue;
        }
        for item in existing_entries(&entry.path())? {
            let key = item["key"].as_str().unwrap();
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
fn format_entry(cache: &Path, mut entry: Value) -> Value {
    use modpkg_ssri::metadata::Entry;
    // formatEntry exposes only public fields and derives path from integrity.
    entry.as_object_mut().unwrap().retain(|key, _| {
        matches!(
            key.as_str(),
            "key" | "integrity" | "size" | "time" | "metadata"
        )
    });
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
    #[test]
    fn listing_file_errors() {
        let cache = tempfile::tempdir().unwrap();
        let path = cache.path().join("bucket");
        // A bucket may disappear after the directory listing.
        assert!(existing_entries(&path).unwrap().is_empty());
        fs::create_dir(&path).unwrap();
        assert_ne!(
            existing_entries(&path).unwrap_err().kind(),
            ErrorKind::NotFound
        );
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

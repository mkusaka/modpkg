//! Reads npm/cacache lib/entry-index.js index-v5 buckets. Public records
//! written by mod live separately because we do not emulate HTTP cache policy.
use modpkg_ssri::{Integrity, from_data};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs,
    io::{self, Error, ErrorKind, Result, Write},
    path::{Path, PathBuf},
};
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

fn bucket_entries(path: &Path) -> Result<Vec<Value>> {
    let data = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(vec![]),
        Err(e) => return Err(e),
    };
    let mut entries = vec![];
    for line in data.split(|b| *b == b'\n') {
        let Some(index) = line.iter().position(|b| *b == b'\t') else {
            continue;
        };
        let body = &line[index + 1..];
        if index != 40 || from_data(body, "sha1")?.hex_digest().as_bytes() != &line[..index] {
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

pub fn find(cache: &Path, key: &str) -> Result<Option<Value>> {
    for index in ["mod-index-v1", "index-v5"] {
        let path = bucket(cache, index, key)?;
        if let Some(item) = bucket_entries(&path)?
            .into_iter()
            .rev()
            .find(|e| e["key"] == key)
        {
            return Ok(item["integrity"].is_string().then_some(item));
        }
    }
    Ok(None)
}
pub fn get(cache: &Path, key: &str) -> Result<Vec<u8>> {
    let item = find(cache, key)?.ok_or_else(|| Error::new(ErrorKind::NotFound, "ENOTCACHED"))?;
    read_entry(cache, &item)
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
        for item in bucket_entries(&entry.path())? {
            let key = item["key"].as_str().unwrap();
            if item["integrity"].is_string() {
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
/// Index already verified content for an explicit public request.
pub fn record(cache: &Path, url: &str, integrity: &Integrity, size: usize) -> Result<()> {
    let key = format!("{HTTP_KEY}{url}");
    let path = bucket(cache, "mod-index-v1", &key)?;
    let data =
        json!({"key":key,"integrity":integrity.to_string(),"size":size,"metadata":{"url":url}})
            .to_string();
    let hash = from_data(data.as_bytes(), "sha1")?.hex_digest();
    let dir = path.parent().unwrap();
    fs::create_dir_all(dir)?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    write!(tmp, "\n{hash}\t{data}")?;
    tmp.persist(path)?;
    Ok(())
}

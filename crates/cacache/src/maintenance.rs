//! npm/cacache lib/verify.js and rm.all for exclusively owned npm caches.
//! The CLI uses verify() instead because its cache also stores tarballs
//! without index-v5 references and may have active writers.
use crate::{VerifyStats, entry_index, verify};
use modpkg_ssri::Integrity;
use serde_json::Value;
use std::{
    collections::{BTreeMap, HashSet},
    fs,
    io::{self, Error, ErrorKind, Write},
    path::{Path, PathBuf},
};

#[derive(Debug, Default, PartialEq, Eq)]
pub struct IndexStats {
    pub content: VerifyStats,
    pub reclaimed_count: u64,
    pub rejected_entries: u64,
    pub total_entries: u64,
    pub missing_content: u64,
}

fn directory(path: &Path) -> io::Result<bool> {
    match path.symlink_metadata() {
        Ok(m) if m.is_dir() => Ok(true),
        Ok(_) => Err(Error::new(
            ErrorKind::InvalidData,
            "expected cache directory",
        )),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

/// Remove npm's two versioned stores only. The caller must own the cache.
pub fn remove_all(cache: &Path) -> io::Result<()> {
    if !directory(cache)? {
        return Ok(());
    }
    for name in ["content-v2", "index-v5"] {
        let dir = cache.join(name);
        if directory(&dir)? {
            fs::remove_dir_all(dir)?
        }
    }
    Ok(())
}

/// Strict, unsigned view for callers that require a modern cache marker.
pub fn last_run(cache: &Path) -> io::Result<u64> {
    last_run_date(cache)?
        .and_then(|millis| u64::try_from(millis).ok())
        .ok_or_else(|| Error::new(ErrorKind::InvalidData, "invalid verification timestamp"))
}

/// Match verify.lastRun's Date result. Valid timestamps are signed epoch
/// milliseconds. An invalid date is None, while a read failure is an error.
pub fn last_run_date(cache: &Path) -> io::Result<Option<i64>> {
    let raw = fs::read(cache.join("_lastverified"))?;
    Ok(verification_millis(&String::from_utf8_lossy(&raw)))
}

// npm constructs new Date(+data). Apply Number's whitespace, radix
// prefixes and fractional notation before Date clips the millisecond value.
fn verification_millis(raw: &str) -> Option<i64> {
    let space = |c: char| c == '\u{feff}' || (c != '\u{85}' && c.is_whitespace());
    let raw = raw.trim_matches(space);
    if raw.is_empty() {
        return Some(0);
    }
    let radix = match raw.as_bytes() {
        [b'0', b'x' | b'X', ..] => Some(16),
        [b'0', b'o' | b'O', ..] => Some(8),
        [b'0', b'b' | b'B', ..] => Some(2),
        _ => None,
    };
    let millis = if let Some(radix) = radix {
        let digits = &raw[2..];
        if digits.starts_with('+') {
            return None;
        }
        u64::from_str_radix(digits, radix).ok()? as f64
    } else {
        raw.parse::<f64>().ok()?.trunc()
    };
    (millis.abs() <= 8_640_000_000_000_000.0).then_some(millis as i64)
}

fn buckets(dir: &Path, depth: u8, out: &mut Vec<PathBuf>) -> io::Result<()> {
    for item in fs::read_dir(dir)? {
        let item = item?;
        let name = item.file_name();
        let bytes = name.as_encoded_bytes();
        if bytes.len() != if depth == 2 { 60 } else { 2 }
            || !bytes
                .iter()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        {
            continue;
        }
        if depth == 2 {
            if item.file_type()?.is_file() {
                out.push(item.path())
            }
        } else if item.file_type()?.is_dir() {
            buckets(&item.path(), depth + 1, out)?
        }
    }
    Ok(())
}

fn paths(cache: &Path, item: &Value) -> Vec<PathBuf> {
    item["integrity"]
        .as_str()
        .and_then(|s| Integrity::parse(s).ok())
        .map(|sri| {
            sri.candidates()
                .map(|hash| crate::content_path(cache, hash))
                .collect()
        })
        .unwrap_or_default()
}

fn rewrite(
    path: &Path,
    items: &[Value],
    valid: &HashSet<PathBuf>,
    cache: &Path,
    stats: &mut IndexStats,
    stat: impl Fn(&Path) -> io::Result<fs::Metadata>,
) -> io::Result<()> {
    let mut temp = tempfile::NamedTempFile::new_in(path.parent().unwrap())?;
    for item in items {
        let mut present = false;
        for candidate in paths(cache, item) {
            if valid.contains(&candidate) {
                match stat(&candidate) {
                    Ok(m) => present = m.is_file(),
                    Err(e) if e.kind() == ErrorKind::NotFound => {}
                    Err(e) => return Err(e),
                }
                if present {
                    break;
                }
            }
        }
        if present {
            temp.write_all(entry_index::line(item)?.as_bytes())?;
            stats.total_entries += 1;
        } else {
            stats.missing_content += 1;
            stats.rejected_entries += 1;
        }
    }
    temp.into_temp_path().persist(path)?;
    Ok(())
}

/// Compact index-v5, verify referenced objects, collect unreferenced content,
/// and prune tmp. Only run on a quiescent, exclusively owned npm cache.
/// This operation intentionally discards digest-only objects. As in npm,
/// the filter runs once to mark live content and again to rebuild the index.
/// Rebuilt buckets contain only npm index fields, including user metadata.
pub fn verify_indexed(cache: &Path, filter: impl Fn(&Value) -> bool) -> io::Result<IndexStats> {
    let mut stats = IndexStats::default();
    if !directory(cache)? {
        crate::util::mkdir(cache)?;
    }
    for marker in ["mod-index-v1", "mod-packuments-v1"] {
        if directory(&cache.join(marker))? {
            return Err(Error::new(
                ErrorKind::InvalidInput,
                "cannot collect mod cache with npm index only",
            ));
        }
    }
    let dir = cache.join("index-v5");
    let tmp = cache.join("tmp");
    let clean_tmp = directory(&tmp)?;
    directory(&cache.join("content-v2"))?;
    let mut files = Vec::new();
    if directory(&dir)? {
        buckets(&dir, 0, &mut files)?;
    }
    let mut live = HashSet::new();
    let mut pending = Vec::new();
    for path in files {
        let mut latest = BTreeMap::new();
        for entry in entry_index::bucket_entries(&path)? {
            let key = entry["key"].as_str().unwrap();
            if entry_index::has_integrity(&entry) {
                latest.insert(key.to_owned(), entry);
            } else {
                latest.remove(key);
            }
        }
        let mut items = Vec::new();
        for entry in latest.into_values() {
            // npm calls the filter with index.lsStream's public entry.
            // Keep the projected path out of the bucket and derive the
            // actual verification candidates independently from integrity.
            let entry = entry_index::format_entry(cache, entry);
            if filter(&entry) {
                live.extend(paths(cache, &entry));
            }
            items.push(entry);
        }
        pending.push((path, items));
    }
    let mut valid = HashSet::new();
    stats.content = verify::scan(cache, |path, sri, content| {
        if !live.contains(path) {
            let size = path.symlink_metadata()?.len();
            fs::remove_file(path)?;
            stats.reclaimed_count += 1;
            content.reclaimed_size += size;
        } else {
            let before = content.verified_content;
            verify::verify_content(path, sri, content)?;
            if content.verified_content > before {
                valid.insert(path.to_owned());
            }
        }
        Ok(())
    })?;
    stats.reclaimed_count += stats.content.bad_content_count;
    // The cache is quiescent. Reuse the public records instead of
    // rereading all buckets as index.ls does after garbage collection.
    for (path, mut items) in pending {
        let previous = items.len();
        items.retain(|entry| filter(entry));
        stats.rejected_entries += (previous - items.len()) as u64;
        for entry in &mut items {
            // rebuildBucket calls index.insert with only these fields.
            entry_index::normalize_integrity(entry);
            let time = &entry["time"];
            if matches!(time, Value::Null | Value::Bool(false))
                || time.as_str() == Some("")
                || time.as_f64() == Some(0.0)
            {
                entry["time"] = entry_index::now_millis().into();
            }
            let keys = ["key", "integrity", "time", "size", "metadata"];
            *entry = entry_index::public_fields(entry.take(), keys);
        }
        rewrite(
            &path,
            &items,
            &valid,
            cache,
            &mut stats,
            Path::symlink_metadata,
        )?;
    }
    if clean_tmp {
        fs::remove_dir_all(tmp)?;
    }
    let mut stamp = tempfile::NamedTempFile::new_in(cache)?;
    write!(stamp, "{}", entry_index::now_millis())?;
    stamp
        .into_temp_path()
        .persist(cache.join("_lastverified"))?;
    Ok(stats)
}

#[cfg(test)]
mod tests {
    use super::*;

    // npm/cacache v21.0.1 lib/entry-index.js formatEntry and
    // lib/verify.js rebuildBucket use public fields and nested metadata.
    #[test]
    fn rebuild_preserves_user_metadata_without_copying_derived_fields() {
        let dir = tempfile::tempdir().unwrap();
        let cache = dir.path();
        let hash = crate::put(cache, "entry", b"data", Default::default()).unwrap();
        let path = crate::content_path(cache, hash.preferred());
        let bucket = entry_index::bucket_path(cache, "entry").unwrap();
        let mut item = entry_index::find(cache, "entry").unwrap().unwrap();
        let metadata = serde_json::json!({"path":"logical", "extra":42});
        item["metadata"] = metadata.clone();
        item["path"] = Value::from("obsolete");
        item["extra"] = Value::from(123);
        fs::write(&bucket, entry_index::line(&item).unwrap()).unwrap();

        let stats = verify_indexed(cache, |record| {
            assert_eq!(record["path"].as_str(), path.to_str());
            assert!(record.get("extra").is_none());
            record["metadata"] == metadata
        })
        .unwrap();
        assert_eq!(stats.total_entries, 1);
        let saved = entry_index::find(cache, "entry").unwrap().unwrap();
        assert_eq!(saved["metadata"], metadata);
        assert!(saved.get("path").is_none());
        assert!(saved.get("extra").is_none());
    }

    // npm/cacache v21.0.1 lib/verify.js rebuildBucket forwards time
    // to entry-index.js insert, which defaults a falsy value to Date.now().
    #[test]
    fn rebuild_defaults_missing_and_falsy_timestamps() {
        let dir = tempfile::tempdir().unwrap();
        let cache = dir.path();
        crate::put(cache, "entry", b"data", Default::default()).unwrap();
        let bucket = entry_index::bucket_path(cache, "entry").unwrap();
        let mut item = entry_index::find(cache, "entry").unwrap().unwrap();
        item.as_object_mut().unwrap().shift_remove("time");
        for time in [None, Some(0), Some(42)] {
            if let Some(time) = time {
                item["time"] = Value::from(time);
            }
            fs::write(&bucket, entry_index::line(&item).unwrap()).unwrap();
            verify_indexed(cache, |_| true).unwrap();
            let saved = entry_index::find(cache, "entry").unwrap().unwrap();
            let actual = saved["time"].as_u64().unwrap();
            if time == Some(42) {
                assert_eq!(actual, 42);
            } else {
                assert!(actual > 42);
            }
        }
    }

    // npm/cacache v21.0.1 lib/verify.js rebuildBucket invokes insert,
    // so an imported record takes the same serialization path as a put.
    #[test]
    fn rebuild_normalizes_the_stored_integrity_after_filtering() {
        let dir = tempfile::tempdir().unwrap();
        let cache = dir.path();
        let hash = crate::put(cache, "entry", b"data", Default::default()).unwrap();
        let bucket = entry_index::bucket_path(cache, "entry").unwrap();
        let mut item = entry_index::find(cache, "entry").unwrap().unwrap();
        let raw = format!(" \t{hash}\n");
        item["integrity"] = Value::from(raw.clone());
        fs::write(&bucket, entry_index::line(&item).unwrap()).unwrap();

        let stats = verify_indexed(cache, |entry| entry["integrity"] == raw).unwrap();
        assert_eq!(stats.total_entries, 1);
        let saved = entry_index::find(cache, "entry").unwrap().unwrap();
        assert_eq!(saved["integrity"], hash.to_string());
    }

    #[test]
    fn rebuild_stat_error() {
        let d = tempfile::tempdir().unwrap();
        let cache = d.path();
        let hash = crate::put(cache, "entry", b"data", Default::default()).unwrap();
        let path = crate::content_path(cache, hash.preferred());
        let entry = entry_index::find(cache, "entry").unwrap().unwrap();
        let bucket = entry_index::bucket_path(cache, "entry").unwrap();
        let bytes = fs::read(&bucket).unwrap();
        let mut stats = IndexStats::default();
        let failure = rewrite(
            &bucket,
            &[entry],
            &HashSet::from([path]),
            cache,
            &mut stats,
            |_| Err(Error::other("stat failed")),
        );
        assert_eq!(failure.unwrap_err().to_string(), "stat failed");
        assert_eq!(fs::read(bucket).unwrap(), bytes);
    }
}

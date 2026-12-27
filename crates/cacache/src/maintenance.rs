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
    time::{SystemTime, UNIX_EPOCH},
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

pub fn last_run(cache: &Path) -> io::Result<u64> {
    fs::read_to_string(cache.join("_lastverified"))?
        .trim()
        .parse()
        .map_err(|_| Error::new(ErrorKind::InvalidData, "invalid verification timestamp"))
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
/// This operation intentionally discards digest-only objects.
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
            if entry["integrity"].is_string() {
                latest.insert(key.to_owned(), entry);
            } else {
                latest.remove(key);
            }
        }
        let mut items = Vec::new();
        for entry in latest.into_values() {
            if filter(&entry) {
                live.extend(paths(cache, &entry));
                items.push(entry);
            } else {
                stats.rejected_entries += 1;
            }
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
    for (path, items) in pending {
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
    write!(
        stamp,
        "{}",
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis()
    )?;
    stamp
        .into_temp_path()
        .persist(cache.join("_lastverified"))?;
    Ok(stats)
}

#[cfg(test)]
mod tests {
    use super::*;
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

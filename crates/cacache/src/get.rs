//! npm/cacache get.stream and get.stream.byDigest. Like npm, chunks must
//! be treated as provisional until the caller receives successful EOF.
use crate::{
    entry_index,
    memoization::{CAPACITY, Memo, Record},
};
use modpkg_ssri::{Integrity, IntegrityStream};
use serde_json::Value;
use std::{
    fs::File,
    io::{self, Cursor, Error, ErrorKind, Read, Write},
    path::{Path, PathBuf},
    sync::Arc,
};

/// Fetch verified bytes and their index metadata in a single lookup.
/// A caller can bypass memoization without allocating a temporary cache.
pub fn get(cache: &Path, key: &str, memo: Option<&mut Memo>) -> io::Result<Record> {
    get_with_size(cache, key, None, memo)
}

pub fn get_with_size(
    cache: &Path,
    key: &str,
    size: Option<u64>,
    mut memo: Option<&mut Memo>,
) -> io::Result<Record> {
    if let Some(hit) = memo.as_mut().and_then(|m| m.cached(cache, key)) {
        return Ok(hit);
    }
    let entry = entry_index::info(cache, key)?
        .ok_or_else(|| Error::new(ErrorKind::NotFound, "ENOTCACHED"))?;
    let data = entry_index::read_entry_with_size(cache, &entry, size)?.into();
    let record = Record { entry, data };
    if let Some(memo) = memo {
        memo.remember(cache, &record.entry, record.data.clone());
    }
    Ok(record)
}

/// Fetch bytes by digest independently of the named entry cache.
pub fn get_by_digest(
    cache: &Path,
    sri: &Integrity,
    memo: Option<&mut Memo>,
) -> io::Result<Arc<[u8]>> {
    get_by_digest_with_size(cache, sri, None, memo)
}

pub fn get_by_digest_with_size(
    cache: &Path,
    sri: &Integrity,
    size: Option<u64>,
    memo: Option<&mut Memo>,
) -> io::Result<Arc<[u8]>> {
    let mut memo = memo.map(|m| (m, sri.to_string()));
    if let Some((m, key)) = &mut memo
        && let Some(hit) = m.cached_digest_key(cache, key)
    {
        return Ok(hit);
    }
    let data: Arc<[u8]> = crate::read_with_size(cache, sri, size)?.into();
    if let Some((memo, key)) = memo {
        memo.store(cache, &key, None, data.clone());
    }
    Ok(data)
}

pub struct CacheRead<'a> {
    input: Box<dyn Read + Send>,
    entry: Option<Value>,
    pending: Option<Pending<'a>>,
    failure: Option<Error>,
}
struct Pending<'a> {
    digest: Integrity,
    stream: IntegrityStream,
    size: Option<u64>,
    save: Option<Save<'a>>,
}
struct Save<'a> {
    cache: PathBuf,
    memo: &'a mut Memo,
    digest: String,
    data: Vec<u8>,
}

pub fn stream<'a>(
    cache: &Path,
    key: &str,
    memo: Option<&'a mut Memo>,
) -> io::Result<CacheRead<'a>> {
    stream_with_size(cache, key, None, memo)
}

/// An explicit size overrides the index for verification, not for metadata.
/// Like npm/cacache, memo hits return previously verified bytes directly.
pub fn stream_with_size<'a>(
    cache: &Path,
    key: &str,
    size: Option<u64>,
    mut memo: Option<&'a mut Memo>,
) -> io::Result<CacheRead<'a>> {
    if let Some(hit) = memo.as_mut().and_then(|m| m.cached(cache, key)) {
        return Ok(CacheRead {
            input: Box::new(Cursor::new(hit.data)),
            entry: Some(hit.entry),
            pending: None,
            failure: None,
        });
    }
    let entry = entry_index::info(cache, key)?
        .ok_or_else(|| Error::new(ErrorKind::NotFound, "ENOTCACHED"))?;
    let sri = Integrity::parse(entry["integrity"].as_str().unwrap_or_default())?;
    // Named reads already carry their digest key in the index entry.
    let memo = memo.map(|m| (m, String::new()));
    open(cache, &sri, Some(entry), size, memo)
}
pub fn stream_by_digest<'a>(
    cache: &Path,
    sri: &Integrity,
    memo: Option<&'a mut Memo>,
) -> io::Result<CacheRead<'a>> {
    stream_by_digest_with_size(cache, sri, None, memo)
}

/// Check the size of a digest stream at EOF when reading from disk.
pub fn stream_by_digest_with_size<'a>(
    cache: &Path,
    sri: &Integrity,
    size: Option<u64>,
    memo: Option<&'a mut Memo>,
) -> io::Result<CacheRead<'a>> {
    let mut memo = memo.map(|m| (m, sri.to_string()));
    if let Some((m, key)) = &mut memo
        && let Some(hit) = m.cached_digest_key(cache, key)
    {
        return Ok(CacheRead {
            input: Box::new(Cursor::new(hit)),
            entry: None,
            pending: None,
            failure: None,
        });
    }
    open(cache, sri, None, size, memo)
}
fn open<'a>(
    cache: &Path,
    sri: &Integrity,
    entry: Option<Value>,
    size: Option<u64>,
    memo: Option<(&'a mut Memo, String)>,
) -> io::Result<CacheRead<'a>> {
    let (input, digest, length) = crate::content::read::with_content_sri(sri, |hash| {
        let path = crate::content_path(cache, hash);
        if !crate::util::check_parent(cache, &path, false)? {
            return Err(Error::new(ErrorKind::NotFound, "ENOTCACHED"));
        }
        let meta = path.symlink_metadata()?;
        if !meta.is_file() {
            return Err(Error::new(ErrorKind::NotFound, "ENOTCACHED"));
        }
        let digest = Integrity::parse(&hash.to_string())?;
        Ok((File::open(path)?, digest, meta.len()))
    })?;
    let stream = IntegrityStream::new(&[&digest.preferred().algorithm])?;
    // getStream passes the explicit option or the indexed size to
    // readStream. In either case a zero selects the observed file length.
    let size = size
        .or_else(|| entry.as_ref()?.get("size")?.as_u64())
        .filter(|n| *n != 0)
        .unwrap_or(length);
    // A verified stream of this size cannot fit in the memo. Avoid
    // retaining a capacity-sized prefix while still verifying every byte.
    let memo = memo.filter(|_| size <= CAPACITY as u64);
    let save = memo.map(|(memo, digest)| Save {
        cache: cache.to_owned(),
        memo,
        digest,
        data: vec![],
    });
    Ok(CacheRead {
        input: Box::new(input),
        entry,
        pending: Some(Pending {
            digest,
            stream,
            size: Some(size),
            save,
        }),
        failure: None,
    })
}
impl CacheRead<'_> {
    fn reject(&mut self, err: Error) -> Error {
        self.input = Box::new(io::empty());
        self.pending = None;
        self.failure = Some(Error::new(err.kind(), err.to_string()));
        err
    }

    /// Metadata is available before the first read and after verification.
    pub fn entry(&self) -> Option<&Value> {
        self.entry.as_ref()
    }
}
impl Read for CacheRead<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        if let Some(err) = &self.failure {
            return Err(Error::new(err.kind(), err.to_string()));
        }
        let n = match self.input.read(buf) {
            Ok(n) => n,
            Err(err) if matches!(err.kind(), ErrorKind::Interrupted | ErrorKind::WouldBlock) => {
                return Err(err);
            }
            Err(err) => return Err(self.reject(err)),
        };
        if let Some(pending) = self.pending.as_mut() {
            if n > 0 {
                if let Err(err) = pending.stream.write_all(&buf[..n]) {
                    return Err(self.reject(err));
                }
                if let Some(save) = &mut pending.save {
                    if save.data.len() + n <= CAPACITY {
                        save.data.extend_from_slice(&buf[..n]);
                    } else {
                        pending.save = None;
                    }
                }
            } else {
                let pending = self.pending.take().unwrap();
                self.input = Box::new(io::empty());
                if let Err(err) = pending.stream.finish(Some(&pending.digest), pending.size) {
                    return Err(self.reject(err));
                }
                if let Some(save) = pending.save {
                    if let Some(item) = &self.entry {
                        save.memo.remember(&save.cache, item, save.data.into());
                    } else {
                        save.memo
                            .store(&save.cache, &save.digest, None, save.data.into());
                    }
                }
            }
        }
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // npm/cacache v21.0.1 test/get.js "basic bulk get", "get without
    // memoization", "get with memoization" and "memoizes data on bulk read".
    #[test]
    fn bulk_get_returns_metadata_and_can_bypass_a_memoized_record() {
        let tmp = tempfile::tempdir().unwrap();
        let cache = tmp.path();
        let mut memo = Memo::default();
        let options = crate::PutOptions {
            metadata: Some(serde_json::json!({"age":42})),
            ..Default::default()
        };
        let first = crate::put(cache, "k", b"one", options).unwrap();
        let hit = crate::get(cache, "k", Some(&mut memo)).unwrap();
        assert_eq!(&*hit.data, b"one");
        assert_eq!(hit.entry["metadata"]["age"], 42);
        assert_eq!(hit.entry["integrity"], first.to_string());
        assert_eq!(hit.entry["size"], 3);
        assert_eq!(memo.cached_digest(cache, &first).unwrap(), hit.data);

        crate::put(cache, "k", b"second", Default::default()).unwrap();
        assert_eq!(memo.get(cache, "k").unwrap(), hit);
        let current = crate::get(cache, "k", None).unwrap();
        assert_eq!(&*current.data, b"second");
        assert_eq!(current.entry["size"], 6);
        assert!(current.entry.get("metadata").is_none());
        let error = crate::get_with_size(cache, "k", Some(3), None).unwrap_err();
        assert_eq!(error.to_string(), "EBADSIZE: expected 3 bytes, got 6");
        assert_eq!(memo.cached(cache, "k").unwrap(), hit);
    }

    // npm/cacache v21.0.1 test/get.js "get.byDigest without memoization"
    // and "get.byDigest with memoization".
    #[test]
    fn bulk_digest_lookups_only_memoize_successful_content_reads() {
        let tmp = tempfile::tempdir().unwrap();
        let cache = tmp.path();
        let mut memo = Memo::default();
        let sri = crate::put(cache, "k", b"data", Default::default()).unwrap();
        let result = crate::get_by_digest_with_size(cache, &sri, Some(5), Some(&mut memo));
        assert!(result.unwrap_err().to_string().starts_with("EBADSIZE"));
        assert!(memo.cached_digest(cache, &sri).is_none());
        let data = crate::get_by_digest(cache, &sri, Some(&mut memo)).unwrap();
        assert_eq!(&*data, b"data");
        assert!(memo.cached(cache, "k").is_none());
        assert!(crate::remove_content(cache, &sri).unwrap());
        assert!(crate::get_by_digest(cache, &sri, None).is_err());
        let hit = memo.by_digest(cache, &sri).unwrap();
        assert!(Arc::ptr_eq(&hit, &data));
    }

    // npm/cacache v21.0.1 test/get.js "memoizes data on stream read".
    // A named stream populates both memo keys. A digest stream only
    // populates its own key, even when both rely on the same disk bytes.
    #[test]
    fn completed_streams_reuse_the_original_memo_keys() {
        let tmp = tempfile::tempdir().unwrap();
        let cache = tmp.path();
        let sri = crate::put(cache, "key", b"data", Default::default()).unwrap();
        for named in [true, false] {
            let mut memo = Memo::default();
            let mut reader = if named {
                stream(cache, "key", Some(&mut memo))
            } else {
                stream_by_digest(cache, &sri, Some(&mut memo))
            }
            .unwrap();
            io::copy(&mut reader, &mut io::sink()).unwrap();
            drop(reader);
            assert_eq!(memo.cached(cache, "key").is_some(), named);
            let digest = memo.cached_digest(cache, &sri).unwrap();
            let hit = memo.by_digest(cache, &sri).unwrap();
            assert!(Arc::ptr_eq(&hit, &digest));
            assert_eq!(&*hit, b"data");
        }
    }

    // npm/cacache v21.0.1 test/get.js, "basic stream get" and
    // "memoizes data on stream read", with an injected source error.
    struct FailOnce {
        error: Option<ErrorKind>,
        remaining: &'static [u8],
    }

    impl Read for FailOnce {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            if let Some(kind) = self.error.take() {
                return Err(Error::new(kind, "source error"));
            }
            self.remaining.read(buf)
        }
    }

    #[test]
    fn failed_stream_cannot_resume_and_publish_partial_data() {
        let dir = tempfile::tempdir().unwrap();
        let cache = dir.path();
        let sri = crate::put(cache, "key", b"data", Default::default()).unwrap();
        for by_digest in [false, true] {
            let mut memo = Memo::default();
            let mut reader = if by_digest {
                stream_by_digest(cache, &sri, Some(&mut memo))
            } else {
                stream(cache, "key", Some(&mut memo))
            }
            .unwrap();
            let mut buf = [0; 2];
            reader.read_exact(&mut buf).unwrap();
            assert_eq!(&buf, b"da");
            reader.input = Box::new(FailOnce {
                error: Some(ErrorKind::Other),
                remaining: b"ta",
            });
            for _ in 0..2 {
                let err = reader.read(&mut buf).unwrap_err();
                assert_eq!(err.to_string(), "source error");
            }
            drop(reader);
            assert!(memo.cached(cache, "key").is_none());
            assert!(memo.cached_digest(cache, &sri).is_none());
        }
    }

    // test/content/read.js, "read: errors if content size does not match size option".
    #[test]
    fn repeated_reads_preserve_the_size_failure_and_never_memoize() {
        let dir = tempfile::tempdir().unwrap();
        let cache = dir.path();
        let sri = crate::put(cache, "key", b"data", Default::default()).unwrap();
        let mut memo = Memo::default();
        let mut reader = stream_with_size(cache, "key", Some(5), Some(&mut memo)).unwrap();
        assert_eq!(reader.entry().unwrap()["size"], 4);
        let mut data = Vec::new();
        let first = reader.read_to_end(&mut data).unwrap_err();
        assert!(first.to_string().starts_with("EBADSIZE"));
        let second = reader.read(&mut [0]).unwrap_err();
        assert_eq!(first.to_string(), second.to_string());
        drop(reader);
        assert!(memo.cached(cache, "key").is_none());
        assert!(memo.cached_digest(cache, &sri).is_none());
    }

    // npm/cacache v21.0.1 get.stream only publishes verified data.
    #[test]
    fn oversized_stream_skips_the_memo_buffer_but_checks_size_at_eof() {
        let dir = tempfile::tempdir().unwrap();
        let cache = dir.path();
        let sri = crate::put(cache, "key", b"data", Default::default()).unwrap();
        let mut memo = Memo::default();
        for size in [CAPACITY as u64, CAPACITY as u64 + 1] {
            let mut reader = stream_with_size(cache, "key", Some(size), Some(&mut memo)).unwrap();
            let pending = reader.pending.as_ref().unwrap();
            assert_eq!(pending.save.is_some(), size == CAPACITY as u64);
            let mut bytes = Vec::new();
            let err = reader.read_to_end(&mut bytes).unwrap_err();
            assert_eq!(bytes, b"data");
            assert!(err.to_string().starts_with("EBADSIZE"));
            drop(reader);
            assert!(memo.cached(cache, "key").is_none());
            assert!(memo.cached_digest(cache, &sri).is_none());
        }
    }

    // npm/cli 7acc3775 cacache/lib/get.js getStream and
    // lib/content/read.js readStream use stat for a zero index size.
    #[test]
    fn zero_index_size_uses_file_length_without_rewriting_metadata() {
        let dir = tempfile::tempdir().unwrap();
        let cache = dir.path();
        let sri = crate::put(cache, "key", b"data", Default::default()).unwrap();
        let options = entry_index::EntryOptions {
            size: Some(0),
            ..Default::default()
        };
        entry_index::insert(cache, "zero", Some(&sri.to_string()), options).unwrap();
        let mut reader = stream(cache, "zero", None).unwrap();
        assert_eq!(reader.entry().unwrap()["size"], 0);
        let mut data = Vec::new();
        reader.read_to_end(&mut data).unwrap();
        assert_eq!(data, b"data");
        assert_eq!(reader.entry().unwrap()["size"], 0);

        let mut bad = stream_with_size(cache, "zero", Some(3), None).unwrap();
        let err = bad.read_to_end(&mut Vec::new()).unwrap_err();
        assert!(err.to_string().starts_with("EBADSIZE"));
    }

    // npm/cacache v21.0.1 test/get.js, "get.stream add new listeners post stream creation",
    // and lib/get.js getStreamDigest forwarding the caller's size to readStream.
    #[test]
    fn explicit_stream_size_checks_disk_reads_and_preserves_metadata() {
        let dir = tempfile::tempdir().unwrap();
        let cache = dir.path();
        let sri = crate::put(cache, "key", b"data", Default::default()).unwrap();
        let mut memo = Memo::default();
        let mut zero = stream_by_digest_with_size(cache, &sri, Some(0), None).unwrap();
        assert_eq!(zero.read_to_end(&mut Vec::new()).unwrap(), 4);
        let mut bad = stream_by_digest_with_size(cache, &sri, Some(5), Some(&mut memo)).unwrap();
        let err = bad.read_to_end(&mut Vec::new()).unwrap_err();
        assert!(err.to_string().starts_with("EBADSIZE"));
        drop(bad);
        assert!(memo.cached_digest(cache, &sri).is_none());

        let mut reader = stream_with_size(cache, "key", Some(4), Some(&mut memo)).unwrap();
        assert_eq!(reader.entry().unwrap()["size"], 4);
        let mut data = Vec::new();
        reader.read_to_end(&mut data).unwrap();
        assert_eq!(data, b"data");
        assert_eq!(reader.entry().unwrap()["size"], 4);
        drop(reader);
        let mut hit = stream_by_digest_with_size(cache, &sri, Some(5), Some(&mut memo)).unwrap();
        data.clear();
        hit.read_to_end(&mut data).unwrap();
        assert_eq!(data, b"data");
    }

    // npm/cacache v21.0.1 test/get.js "basic stream get" and
    // lib/content/read.js readStream. A short read after stat fails the
    // size check before checksum verification or memo publication.
    #[test]
    fn digest_stream_checks_the_observed_file_length_at_eof() {
        let dir = tempfile::tempdir().unwrap();
        let cache = dir.path();
        let sri = crate::put(cache, "key", b"data", Default::default()).unwrap();
        for size in [None, Some(0), Some(4)] {
            let mut memo = Memo::default();
            let mut reader =
                stream_by_digest_with_size(cache, &sri, size, Some(&mut memo)).unwrap();
            reader.input = Box::new(Cursor::new(b"da"));
            let error = reader.read_to_end(&mut Vec::new()).unwrap_err();
            assert_eq!(error.to_string(), "EBADSIZE: expected 4 bytes, got 2");
            drop(reader);
            assert!(memo.cached_digest(cache, &sri).is_none());
        }
    }

    #[test]
    fn interrupted_stream_can_complete_and_memoize_after_verification() {
        let dir = tempfile::tempdir().unwrap();
        let cache = dir.path();
        let sri = crate::put(cache, "key", b"data", Default::default()).unwrap();
        let mut memo = Memo::default();
        let mut reader = stream_by_digest(cache, &sri, Some(&mut memo)).unwrap();
        reader.input = Box::new(FailOnce {
            error: Some(ErrorKind::Interrupted),
            remaining: b"data",
        });
        let mut data = Vec::new();
        reader.read_to_end(&mut data).unwrap();
        drop(reader);
        assert_eq!(data, b"data");
        assert!(memo.cached(cache, "key").is_none());
        assert_eq!(memo.cached_digest(cache, &sri).unwrap().as_ref(), b"data");
    }
}

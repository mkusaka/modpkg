//! npm/cacache get.stream and get.stream.byDigest. Like npm, chunks must
//! be treated as provisional until the caller receives successful EOF.
use crate::{
    entry_index,
    memoization::{CAPACITY, Memo},
};
use modpkg_ssri::{Integrity, IntegrityStream};
use serde_json::Value;
use std::{
    fs::File,
    io::{self, Cursor, Error, ErrorKind, Read, Write},
    path::{Path, PathBuf},
};

pub struct CacheRead<'a> {
    input: Box<dyn Read + Send>,
    entry: Option<Value>,
    pending: Option<Pending<'a>>,
    failed: bool,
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
    mut memo: Option<&'a mut Memo>,
) -> io::Result<CacheRead<'a>> {
    if let Some(hit) = memo.as_mut().and_then(|m| m.cached(cache, key)) {
        return Ok(CacheRead {
            input: Box::new(Cursor::new(hit.data)),
            entry: Some(hit.entry),
            pending: None,
            failed: false,
        });
    }
    let entry = entry_index::info(cache, key)?
        .ok_or_else(|| Error::new(ErrorKind::NotFound, "ENOTCACHED"))?;
    let sri = Integrity::parse(entry["integrity"].as_str().unwrap_or_default())?;
    open(cache, &sri, Some(entry), memo)
}
pub fn stream_by_digest<'a>(
    cache: &Path,
    sri: &Integrity,
    mut memo: Option<&'a mut Memo>,
) -> io::Result<CacheRead<'a>> {
    if let Some(hit) = memo.as_mut().and_then(|m| m.cached_digest(cache, sri)) {
        return Ok(CacheRead {
            input: Box::new(Cursor::new(hit)),
            entry: None,
            pending: None,
            failed: false,
        });
    }
    open(cache, sri, None, memo)
}
fn open<'a>(
    cache: &Path,
    sri: &Integrity,
    entry: Option<Value>,
    memo: Option<&'a mut Memo>,
) -> io::Result<CacheRead<'a>> {
    let (input, digest) = crate::content::read::with_content_sri(sri, |hash| {
        let path = crate::content_path(cache, hash);
        if !crate::util::check_parent(cache, &path, false)? || !path.symlink_metadata()?.is_file() {
            return Err(Error::new(ErrorKind::NotFound, "ENOTCACHED"));
        }
        Ok((File::open(path)?, Integrity::parse(&hash.to_string())?))
    })?;
    let stream = IntegrityStream::new(&[&digest.preferred().algorithm])?;
    let size = entry.as_ref().and_then(|v| v["size"].as_u64());
    let save = memo.map(|memo| Save {
        cache: cache.to_owned(),
        memo,
        digest: sri.to_string(),
        data: vec![],
    });
    Ok(CacheRead {
        input: Box::new(input),
        entry,
        pending: Some(Pending {
            digest,
            stream,
            size,
            save,
        }),
        failed: false,
    })
}
impl CacheRead<'_> {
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
        if self.failed {
            return Err(Error::new(
                ErrorKind::InvalidData,
                "EINTEGRITY: rejected stream",
            ));
        }
        let n = self.input.read(buf)?;
        if let Some(pending) = self.pending.as_mut() {
            if n > 0 {
                pending.stream.write_all(&buf[..n])?;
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
                self.failed = true;
                pending.stream.finish(Some(&pending.digest), pending.size)?;
                self.failed = false;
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

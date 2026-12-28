//! Incremental verifier corresponding to IntegrityStream in npm/ssri.
use crate::{Hash, Integrity, invalid};
use sha1::Sha1;
use sha2::{Sha256, Sha384, Sha512, digest::DynDigest};
use std::io::{self, Error, ErrorKind, Read, Result, Write};

pub struct IntegrityStream {
    hashes: Vec<(String, Box<dyn DynDigest + Send>)>,
    size: u64,
}

#[derive(Debug)]
pub struct StreamResult {
    pub integrity: Integrity,
    pub size: u64,
    pub verified: Option<Hash>,
}

impl IntegrityStream {
    /// Empty algorithm lists use npm's SHA-512 default.
    pub fn new(algorithms: &[&str]) -> Result<Self> {
        let mut hashes = Vec::new();
        let algorithms = if algorithms.is_empty() {
            &["sha512"][..]
        } else {
            algorithms
        };
        for &algorithm in algorithms {
            let hash: Box<dyn DynDigest + Send> = match algorithm {
                "sha1" => Box::<Sha1>::default(),
                "sha256" => Box::<Sha256>::default(),
                "sha384" => Box::<Sha384>::default(),
                "sha512" => Box::<Sha512>::default(),
                _ => return Err(invalid()),
            };
            hashes.push((algorithm.to_owned(), hash));
        }
        Ok(Self { hashes, size: 0 })
    }
    pub fn finish(self, expected: Option<&Integrity>, size: Option<u64>) -> Result<StreamResult> {
        if let Some(size) = size
            && size != self.size
        {
            return Err(Error::new(
                ErrorKind::InvalidData,
                format!("EBADSIZE: expected {size} bytes, got {}", self.size),
            ));
        }
        let integrity = Integrity(
            self.hashes
                .into_iter()
                .map(|(algorithm, digest)| Hash {
                    algorithm,
                    digest: digest.finalize().into_vec(),
                })
                .collect(),
        );
        let verified = expected
            .map(|sri| {
                sri.candidates()
                    .find(|hash| integrity.0.contains(hash))
                    .cloned()
                    .ok_or_else(invalid)
            })
            .transpose()?;
        Ok(StreamResult {
            size: self.size,
            integrity,
            verified,
        })
    }
}
impl Write for IntegrityStream {
    fn write(&mut self, data: &[u8]) -> Result<usize> {
        self.size = self
            .size
            .checked_add(data.len() as u64)
            .ok_or_else(invalid)?;
        for (_, hash) in &mut self.hashes {
            hash.update(data);
        }
        Ok(data.len())
    }
    fn flush(&mut self) -> Result<()> {
        Ok(())
    }
}
pub fn from_stream(mut input: impl Read, algorithms: &[&str]) -> Result<Integrity> {
    let mut stream = IntegrityStream::new(algorithms)?;
    io::copy(&mut input, &mut stream)?;
    Ok(stream.finish(None, None)?.integrity)
}
impl Integrity {
    pub fn check_stream(&self, input: impl Read, size: Option<u64>) -> Result<StreamResult> {
        self.check_stream_with(input, size, &[])
    }

    pub fn check_stream_with(
        &self,
        mut input: impl Read,
        size: Option<u64>,
        algorithms: &[&str],
    ) -> Result<StreamResult> {
        let mut algorithms = algorithms.to_vec();
        let preferred = self.preferred().algorithm.as_str();
        if !algorithms.contains(&preferred) {
            algorithms.push(preferred);
        }
        let mut stream = IntegrityStream::new(&algorithms)?;
        io::copy(&mut input, &mut stream)?;
        stream.finish(Some(self), size)
    }

    pub fn with_options(&self, options: &[&str]) -> String {
        let suffix = if options.is_empty() {
            String::new()
        } else {
            format!("?{}", options.join("?"))
        };
        self.0
            .iter()
            .map(|h| format!("{h}{suffix}"))
            .collect::<Vec<_>>()
            .join(" ")
    }
}
impl IntegrityStream {
    /// Like the upstream passthrough stream, output is unverified until finish succeeds.
    pub fn copy_to(&mut self, input: impl Read, output: impl Write) -> Result<()> {
        self.copy_buffered(input, output, &mut [0u8; 8192])
    }

    /// Use a bounded heap buffer for large disk-to-disk snapshots.
    /// As with copy_to, verify the completed stream before exposing the output.
    pub fn copy_large_to(&mut self, input: impl Read, output: impl Write) -> Result<()> {
        self.copy_buffered(input, output, &mut vec![0; 64 * 1024])
    }

    fn copy_buffered(
        &mut self,
        mut input: impl Read,
        mut output: impl Write,
        buf: &mut [u8],
    ) -> Result<()> {
        loop {
            let len = match input.read(buf) {
                Ok(0) => return Ok(()),
                Ok(n) => n,
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                Err(e) => return Err(e),
            };
            output.write_all(&buf[..len])?;
            self.write_all(&buf[..len])?;
        }
    }
}

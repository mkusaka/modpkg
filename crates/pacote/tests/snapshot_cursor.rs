//! Whole-archive operations must not depend on the verified spool's
//! storage backend, its read cursor or the chunk size of the source.
use modpkg_cacache::VerifiedContent;
use modpkg_pacote::extracted::{extract_verified, matches_verified};
use modpkg_ssri::{Integrity, from_data};
use std::io::{self, ErrorKind, Read};

const LIMIT: usize = 4 * 1024 * 1024;

fn archive(size: usize) -> Vec<u8> {
    // A regular ustar header and two terminating blocks.
    let payload = (size - 3 * 512) as u64;
    let mut tar = tar::Builder::new(Vec::new());
    let mut header = tar::Header::new_ustar();
    header.set_size(payload);
    header.set_mode(0o644);
    tar.append_data(&mut header, "package/data", io::repeat(42).take(payload))
        .unwrap();
    let data = tar.into_inner().unwrap();
    assert_eq!(data.len(), size);
    data
}

#[test]
fn inspecting_a_verified_prefix_does_not_change_extraction_or_comparison() {
    for size in [LIMIT, LIMIT + 512] {
        let data = archive(size);
        let sri = from_data(&data, "sha512").unwrap().to_string();
        let pin = Integrity::parse(&sri).unwrap();
        let inspect = |length| {
            let mut content = VerifiedContent::from_reader(&data[..], &pin, length).unwrap();
            assert_eq!(content.as_slice().is_some(), size == LIMIT);
            let mut prefix = [0; 512];
            content.read_exact(&mut prefix).unwrap();
            assert_eq!(prefix, data[..512]);
            content
        };
        let dir = tempfile::tempdir().unwrap();
        extract_verified(inspect(None), &sri, dir.path(), None).unwrap();
        let file = dir.path().join("data");
        assert_eq!(std::fs::read(&file).unwrap(), data[512..size - 1024]);
        assert!(matches_verified(inspect(Some(size as u64)), dir.path()).unwrap());
    }
}

struct Chunks<'a> {
    data: &'a [u8],
    interrupted: bool,
    final_error: bool,
}

impl Read for Chunks<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if !self.interrupted {
            self.interrupted = true;
            return Err(ErrorKind::Interrupted.into());
        }
        if self.data.is_empty() && self.final_error {
            return Err(ErrorKind::ConnectionReset.into());
        }
        let count = buf.len().min(701);
        self.data.read(&mut buf[..count])
    }
}

#[test]
fn short_reads_retry_interruptions_but_require_a_clean_eof() {
    let data = include_bytes!("fixtures/abbrev-1.1.1.tgz");
    let sri = from_data(data, "sha512").unwrap().to_string();
    let pin = Integrity::parse(&sri).unwrap();
    let size = Some(data.len() as u64);
    let read = |final_error| {
        let chunks = Chunks {
            data,
            interrupted: false,
            final_error,
        };
        VerifiedContent::from_reader(chunks, &pin, size)
    };
    assert_eq!(read(false).unwrap().into_bytes().unwrap(), &data[..]);
    // All expected bytes arrived, but the transport never reported EOF.
    let Err(error) = read(true) else {
        panic!("accepted a snapshot from an incomplete stream");
    };
    assert_eq!(error.kind(), ErrorKind::ConnectionReset);
}

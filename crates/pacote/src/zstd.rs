//! Streaming Zstandard input for node-tar compatible package readers.
//! The caller owns the aggregate decoded byte limit and drains to EOF.
use ruzstd::decoding::{BlockDecodingStrategy, FrameDecoder};
use std::io::{self, BufRead, Error, ErrorKind, Read};

pub const MAGIC: [u8; 4] = [0x28, 0xb5, 0x2f, 0xfd];

// Node v24.24.0 src/node_zlib.cc returns Z_BUF_ERROR when a frame
// has started but its final input ends before the frame is complete.
fn truncated() -> Error {
    let kind = ErrorKind::UnexpectedEof;
    let error = Error::new(kind, "unexpected end of file");
    Error::new(kind, super::CodecError(error, kind))
}

fn input_error(error: Error) -> Error {
    if error.kind() == ErrorKind::UnexpectedEof {
        truncated()
    } else {
        error
    }
}

fn decoder_error(error: impl std::error::Error + Send + Sync + 'static) -> Error {
    // ruzstd nests read errors inside header, block and checksum errors.
    // Only propagate EOF from the decoder, never a short tar member.
    let mut source = error.source();
    while let Some(cause) = source {
        if let Some(io) = cause.downcast_ref::<Error>()
            && io.kind() == ErrorKind::UnexpectedEof
        {
            return truncated();
        }
        source = cause.source();
    }
    Error::new(ErrorKind::InvalidData, error)
}

pub(super) struct Decoder<R> {
    input: R,
    frame: FrameDecoder,
    expected: Option<u64>,
    produced: u64,
    failure: Option<ErrorKind>,
}

pub fn reader(input: impl BufRead) -> io::Result<impl Read> {
    extraction_reader(input)
}

pub(super) fn extraction_reader<R: BufRead>(input: R) -> io::Result<Decoder<R>> {
    // Retain ruzstd's streaming window cap even for single-segment frames.
    let mut decoder = Decoder {
        input,
        frame: FrameDecoder::new(),
        expected: None,
        produced: 0,
        failure: None,
    };
    decoder.start().map_err(input_error)?;
    Ok(decoder)
}

impl<R: BufRead> Decoder<R> {
    pub(super) fn truncation(&self) -> Option<Error> {
        (self.failure == Some(ErrorKind::UnexpectedEof)).then(truncated)
    }

    fn start(&mut self) -> io::Result<()> {
        // content_size() returns zero both when absent and for an
        // explicitly empty frame. The descriptor distinguishes the two.
        let mut header = [0; 5];
        self.input.read_exact(&mut header)?;
        if !header.starts_with(&MAGIC) {
            return Err(Error::new(ErrorKind::InvalidData, "invalid zstd frame"));
        }
        self.frame
            .reset(header.as_slice().chain(&mut self.input))
            .map_err(decoder_error)?;
        self.expected = (header[4] & 0xe0 != 0).then(|| self.frame.content_size());
        self.produced = 0;
        Ok(())
    }

    // Node v24.24.0 src/node_zlib.cc accepts skippable frames after
    // a Zstandard frame. Discard their payloads without allocating a
    // buffer of the declared size. Initial detection still needs MAGIC.
    fn next_frame(&mut self) -> io::Result<bool> {
        loop {
            match self.input.fill_buf()?.first().copied() {
                None => return Ok(false),
                Some(0x50..=0x5f) => {}
                Some(_) => {
                    self.start()?;
                    return Ok(true);
                }
            }
            let mut header = [0; 8];
            self.input.read_exact(&mut header)?;
            if header[1..4] != [0x2a, 0x4d, 0x18] {
                return Err(Error::new(ErrorKind::InvalidData, "invalid zstd frame"));
            }
            let size = u32::from_le_bytes(header[4..].try_into().unwrap()) as u64;
            if io::copy(&mut self.input.by_ref().take(size), &mut io::sink())? != size {
                return Err(Error::from(ErrorKind::UnexpectedEof));
            }
        }
    }

    fn finish(&self) -> io::Result<()> {
        if self.expected.is_some_and(|size| size != self.produced) {
            return Err(Error::new(ErrorKind::InvalidData, "incorrect zstd size"));
        }
        // ruzstd reports, but does not compare, the optional frame
        // checksum. Check only after all output has been collected.
        if let Some(expected) = self.frame.get_checksum_from_data()
            && self.frame.get_calculated_checksum() != Some(expected)
        {
            return Err(Error::new(ErrorKind::InvalidData, "incorrect zstd checksum"));
        }
        Ok(())
    }
}

impl<R: BufRead> Read for Decoder<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        // A tar reader may probe for a nearby codec error after an
        // invalid first header. Never resume a failed frame decoder.
        if self.failure.is_some() {
            return Err(Error::new(ErrorKind::InvalidData, "invalid zstd frame"));
        }
        let result = self.read_frame(buf);
        self.failure = result.as_ref().err().map(Error::kind);
        result
    }
}

impl<R: BufRead> Decoder<R> {
    fn read_frame(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        loop {
            if self.frame.can_collect() > 0 {
                let count = self.frame.read(buf)?;
                self.produced += count as u64;
                return Ok(count);
            }
            if self.frame.is_finished() {
                self.finish()?;
                if !self.next_frame().map_err(input_error)? {
                    return Ok(0);
                }
            } else {
                self.frame
                    .decode_blocks(&mut self.input, BlockDecodingStrategy::UptoBlocks(1))
                    .map_err(decoder_error)?;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // A single-segment frame with one last raw block carrying "abc".
    const ABC: &[u8] = b"\x28\xb5\x2f\xfd\x20\x03\x19\0\0abc";

    fn decode(input: &[u8]) -> io::Result<Vec<u8>> {
        let mut output = Vec::new();
        crate::tar_reader(input)?.read_to_end(&mut output)?;
        Ok(output)
    }

    #[test]
    fn consecutive_frames_share_the_decoded_stream() {
        assert_eq!(decode(&[ABC, ABC].concat()).unwrap(), b"abcabc");
        // With no content-size field, the next byte is the window
        // descriptor. Its zero value must not require an empty result.
        let mut unknown = ABC.to_vec();
        unknown[4..6].fill(0);
        assert_eq!(decode(&unknown).unwrap(), b"abc");
    }

    #[test]
    fn skippable_frames_between_members_do_not_change_output() {
        let empty = b"\x50\x2a\x4d\x18\0\0\0\0";
        let note = b"\x5f\x2a\x4d\x18\x03\0\0\0xyz";
        let bytes = [ABC, empty, note, ABC, note].concat();
        assert_eq!(decode(&bytes).unwrap(), b"abcabc");
        for len in 1..note.len() {
            assert!(decode(&[ABC, &note[..len]].concat()).is_err());
        }
        assert!(decode(&[ABC, b"Some junk"].concat()).is_err());
    }

    #[test]
    fn incomplete_zstd_frames_are_not_reported_as_invalid_tar_headers() {
        let dir = tempfile::tempdir().unwrap();
        for len in MAGIC.len()..ABC.len() {
            let bytes = &ABC[..len];
            let read = decode(bytes).unwrap_err();
            let extract = crate::extract(bytes, dir.path()).unwrap_err();
            for error in [read, extract] {
                assert_eq!(crate::archive_error_code(&error), "Z_BUF_ERROR", "{len}");
                assert_eq!(error.to_string(), "unexpected end of file");
            }
        }
        let error = crate::extract(ABC, dir.path()).unwrap_err();
        assert_eq!(crate::archive_error_code(&error), "ETAR");
    }

    #[test]
    fn truncated_next_frame_precedes_an_unrecognized_tar_header() {
        // Node v24.24.0 ZstdDecompressContext consumes adjacent frames.
        // This RLE block expands to one non-tar header.
        let frame = b"\x28\xb5\x2f\xfd\x60\0\x01\x03\x10\0z";
        assert_eq!(decode(frame).unwrap(), vec![b'z'; 512]);
        let dir = tempfile::tempdir().unwrap();
        let bad = [frame.as_slice(), &MAGIC].concat();
        let error = crate::extract(&bad, dir.path()).unwrap_err();
        assert_eq!(crate::archive_error_code(&error), "Z_BUF_ERROR");
        assert_eq!(dir.path().read_dir().unwrap().count(), 0);
    }

    // node-tar parse.js waits for decompression before reporting a
    // short tar block. A second frame can contain just the padding.
    #[test]
    fn truncated_frame_while_reading_member_padding_retains_the_codec_error() {
        let mut header = tar::Header::new_ustar();
        header.set_path("package/a").unwrap();
        header.set_mode(0o644);
        header.set_size(1);
        header.set_cksum();
        // A complete 513-byte raw frame ending immediately after the file.
        let mut bytes = b"\x28\xb5\x2f\xfd\x60\x01\x01\x09\x10\0".to_vec();
        bytes.extend_from_slice(header.as_bytes());
        bytes.push(b'a');
        let dir = tempfile::tempdir().unwrap();
        let error = crate::extract(&bytes, dir.path()).unwrap_err();
        assert_eq!(crate::archive_error_code(&error), "ETAR");

        bytes.extend_from_slice(&MAGIC);
        let dir = tempfile::tempdir().unwrap();
        let error = crate::extract(&bytes, dir.path()).unwrap_err();
        assert_eq!(crate::archive_error_code(&error), "Z_BUF_ERROR");
        assert_eq!(error.to_string(), "unexpected end of file");
    }

    #[test]
    fn invalid_frames_do_not_end_the_stream_successfully() {
        let mut wrong_size = ABC.to_vec();
        wrong_size[5] = 4;
        assert!(decode(&wrong_size).is_err());
        let mut bad_checksum = ABC.to_vec();
        bad_checksum[4] |= 4;
        bad_checksum.extend([0; 4]);
        assert!(decode(&bad_checksum).is_err());
        assert!(decode(&ABC[..ABC.len() - 1]).is_err());
        assert!(decode(&[ABC, &ABC[..5]].concat()).is_err());
        assert!(decode(&[ABC, b"trailing data"].concat()).is_err());
    }
}

//! Discard gzip metadata without retaining attacker-controlled names or comments.
//! flate2 stores these fields and bounds each at 65535 bytes. Node's gunzip
//! consumes them through the NUL terminator without exposing them to tar.
use flate2::{CrcReader, bufread::DeflateDecoder};
use std::io::{self, BufRead, Error, ErrorKind, Read};

type Input<R> = io::Chain<io::Cursor<[u8; 5]>, R>;
pub(super) type Member<R> = CrcReader<DeflateDecoder<Input<R>>>;

fn invalid(reason: &'static str) -> Error {
    Error::new(ErrorKind::InvalidData, reason)
}

// flate2 reports a generic deflate error. At the first block boundary
// RFC 1951 gives us enough information for more specific zlib errors.
fn deflate<R: BufRead>(mut source: R) -> io::Result<Member<R>> {
    let mut prefix = io::Cursor::new([0; 5]);
    prefix.set_position(5);
    let first = *source.fill_buf()?.first().ok_or(ErrorKind::UnexpectedEof)?;
    match (first >> 1) & 3 {
        0 => {
            // A stored block aligns to the next byte before LEN and NLEN.
            // Replay the header even when it spans several input buffers.
            let bytes = prefix.get_mut();
            source.read_exact(bytes)?;
            let len = u16::from_le_bytes([bytes[1], bytes[2]]);
            let nlen = u16::from_le_bytes([bytes[3], bytes[4]]);
            if len != !nlen {
                return Err(invalid("invalid stored block lengths"));
            }
            prefix.set_position(0);
        }
        // RFC 1951 §3.2.6: reserved fixed symbols 286 and 287 start
        // with 1100011. The first five bits follow BFINAL/BTYPE, then
        // the two low bits of the next byte. Either last bit is invalid.
        1 if first >> 3 == 0b00011 => {
            let bytes = &mut prefix.get_mut()[3..];
            source.read_exact(bytes)?;
            if bytes[1] & 3 == 3 {
                return Err(invalid("invalid literal/length code"));
            }
            prefix.set_position(3);
        }
        2 => {
            // zlib waits for the entire 17-bit dynamic block header before
            // checking HLIT and HDIST. Keep contiguous input on the fast path.
            let fields = if let Some(bytes) = source.fill_buf()?.get(..3) {
                [bytes[0], bytes[1]]
            } else {
                let bytes = &mut prefix.get_mut()[2..];
                source.read_exact(bytes)?;
                let fields = [bytes[0], bytes[1]];
                prefix.set_position(2);
                fields
            };
            // 257 + HLIT <= 286 and 1 + HDIST <= 30.
            if (fields[0] >> 3) > 29 || (fields[1] & 31) > 29 {
                return Err(invalid("too many length or distance symbols"));
            }
        }
        3 => return Err(invalid("invalid block type")),
        _ => {}
    }
    Ok(CrcReader::new(DeflateDecoder::new(prefix.chain(source))))
}

#[cfg(test)]
const PLAIN: &[u8] = &[31, 139, 8, 0, 0, 0, 0, 0, 0, 255];

// GzDecoder combines CRC and ISIZE mismatches into one error. Node's
// gunzip reports them separately and checks the checksum first.
pub(super) fn finish<R: BufRead>(member: Member<R>) -> io::Result<R> {
    let crc = member.crc().sum();
    let size = member.crc().amount();
    let (_, mut reader) = member.into_inner().into_inner().into_inner();
    let checksum = (crc, "incorrect data check");
    let length = (size, "incorrect length check");
    for (expected, reason) in [checksum, length] {
        let mut bytes = [0; 4];
        reader.read_exact(&mut bytes)?;
        if u32::from_le_bytes(bytes) != expected {
            return Err(invalid(reason));
        }
    }
    Ok(reader)
}

pub(super) fn member<R: BufRead>(mut source: R) -> io::Result<Member<R>> {
    if let Some(header) = source.fill_buf()?.get(..10)
        && header[..4] == [31, 139, 8, 0]
    {
        source.consume(10);
        return deflate(source);
    }
    let mut reader = CrcReader::new(source);
    let mut magic = [0; 2];
    reader.read_exact(&mut magic)?;
    if magic != [31, 139] {
        return Err(invalid("incorrect header check"));
    }
    let mut options = [0; 2];
    reader.read_exact(&mut options)?;
    let [method, flags] = options;
    if method != 8 {
        return Err(invalid("unknown compression method"));
    }
    if flags & 0xe0 != 0 {
        return Err(invalid("unknown header flags set"));
    }
    reader.read_exact(&mut [0; 6])?;
    if flags & 4 != 0 {
        let mut extra = [0; 2];
        reader.read_exact(&mut extra)?;
        let length = u64::from(u16::from_le_bytes(extra));
        if io::copy(&mut reader.by_ref().take(length), &mut io::sink())? != length {
            return Err(ErrorKind::UnexpectedEof.into());
        }
    }
    for flag in [8, 16] {
        if flags & flag == 0 {
            continue;
        }
        loop {
            let buf = reader.fill_buf()?;
            if buf.is_empty() {
                return Err(ErrorKind::UnexpectedEof.into());
            }
            if let Some(end) = buf.iter().position(|&b| b == 0) {
                reader.consume(end + 1);
                break;
            }
            let len = buf.len();
            reader.consume(len);
        }
    }
    if flags & 2 != 0 {
        let expected = reader.crc().sum() as u16;
        let mut bytes = [0; 2];
        reader.read_exact(&mut bytes)?;
        if expected != u16::from_le_bytes(bytes) {
            return Err(invalid("header crc mismatch"));
        }
    }
    deflate(reader.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ArchiveDecoder, archive_error_code};
    use flate2::{Compression, Crc, write::GzEncoder};
    use std::io::{BufReader, Write};

    fn stream(payload: &[u8]) -> Vec<u8> {
        let mut encoder = GzEncoder::new(Vec::new(), Compression::fast());
        encoder.write_all(payload).unwrap();
        encoder.finish().unwrap()
    }

    #[test]
    fn optional_fields_cross_small_buffers_and_member_boundaries() {
        let mut header = PLAIN.to_vec();
        header[3] = 31;
        header.extend_from_slice(b"\x04\x00abcd");
        for _ in 0..2 {
            header.extend(std::iter::repeat_n(b'x', 66_000));
            header.push(0);
        }
        let mut crc = Crc::new();
        crc.update(&header);
        let checksum = header.len();
        header.extend((crc.sum() as u16).to_le_bytes());
        header.extend_from_slice(&stream(b"payload")[10..]);
        let mut data = stream(b"first");
        data.extend(&header);
        let mut decoder =
            ArchiveDecoder::new(BufReader::with_capacity(7, data.as_slice())).unwrap();
        let mut output = Vec::new();
        decoder.read_to_end(&mut output).unwrap();
        assert_eq!(output, b"firstpayload");
        header[checksum] ^= 1;
        let err = ArchiveDecoder::new(&header[..]).err().unwrap();
        assert_eq!(archive_error_code(&err), "Z_DATA_ERROR");
        assert_eq!(err.to_string(), "header crc mismatch");
    }

    #[test]
    fn stored_blocks_replay_split_headers_and_distinguish_invalid_lengths() {
        let mut data = PLAIN.to_vec();
        data.extend([1, 0, 0, 255, 255]);
        data.extend([0; 8]);
        data.extend(stream(b"next"));
        for capacity in [1, 3, 64] {
            let reader = BufReader::with_capacity(capacity, data.as_slice());
            let mut decoder = ArchiveDecoder::new(reader).unwrap();
            let mut output = Vec::new();
            decoder.read_to_end(&mut output).unwrap();
            assert_eq!(output, b"next");
        }
        data[13] ^= 1;
        let err = ArchiveDecoder::new(&data[..]).err().unwrap();
        assert_eq!(err.to_string(), "invalid stored block lengths");
        data[10] = 7;
        let err = ArchiveDecoder::new(&data[..]).err().unwrap();
        assert_eq!(err.to_string(), "invalid block type");
    }

    // Node 24.24.0 deps/zlib/inflate.c, LEN state.
    #[test]
    fn reserved_fixed_symbols_require_the_complete_first_code() {
        for capacity in [1, 2, 64] {
            for block in [[26, 3], [26, 7], [27, 3], [27, 7], [27, 255]] {
                let mut data = PLAIN.to_vec();
                data.extend(block);
                let reader = BufReader::with_capacity(capacity, data.as_slice());
                let err = ArchiveDecoder::new(reader).err().unwrap();
                assert_eq!(archive_error_code(&err), "Z_DATA_ERROR");
                assert_eq!(err.to_string(), "invalid literal/length code");

                let reader = BufReader::with_capacity(capacity, &data[..11]);
                let err = ArchiveDecoder::new(reader).err().unwrap();
                assert_eq!(archive_error_code(&err), "Z_BUF_ERROR");
            }
            // The adjacent length symbol 285 is not a reserved code.
            let mut data = PLAIN.to_vec();
            data.extend([27, 5]);
            let reader = BufReader::with_capacity(capacity, data.as_slice());
            assert!(ArchiveDecoder::new(reader).is_ok());
        }
    }

    #[test]
    fn dynamic_counts_are_checked_after_all_header_bits_arrive() {
        for capacity in [1, 2, 64] {
            for header in [[245, 0, 0], [5, 30, 0], [253, 31, 0]] {
                let mut data = PLAIN.to_vec();
                data.extend(header);
                let reader = BufReader::with_capacity(capacity, data.as_slice());
                let err = ArchiveDecoder::new(reader).err().unwrap();
                assert_eq!(archive_error_code(&err), "Z_DATA_ERROR");
                assert_eq!(err.to_string(), "too many length or distance symbols");
                let reader = BufReader::with_capacity(capacity, &data[..12]);
                let err = ArchiveDecoder::new(reader).err().unwrap();
                assert_eq!(archive_error_code(&err), "Z_BUF_ERROR");
            }
            // Both counts are at the zlib limit. HCLEN starts in bit 5.
            let mut data = PLAIN.to_vec();
            data.extend([237, 253, 1]);
            let reader = BufReader::with_capacity(capacity, data.as_slice());
            assert!(ArchiveDecoder::new(reader).is_ok());
        }
    }

    #[test]
    fn dynamic_headers_replay_the_first_three_bytes_across_small_buffers() {
        // gzip.compress(b'A' * 2600, mtime=0) without the fixed header.
        let mut data = PLAIN.to_vec();
        data.extend(b"\xed\xc1\x81\x00\x00\x00\x00\xc3\x20\xb6\xf9\x4b\x1d\xe0");
        data.extend(b"\x0a\x55\x01\x00\xc0\x1b\x7d\xe9\xd8\x6f\x28\x0a\x00\x00");
        data.extend(stream(b"tail"));
        let mut expected = vec![b'A'; 2600];
        expected.extend(b"tail");
        for capacity in [1, 2, 3, 64] {
            let reader = BufReader::with_capacity(capacity, data.as_slice());
            let mut decoder = ArchiveDecoder::new(reader).unwrap();
            let mut output = Vec::new();
            decoder.read_to_end(&mut output).unwrap();
            assert_eq!(output, expected);
        }
    }

    #[test]
    fn trailer_errors_are_specific_even_across_single_byte_reads() {
        for (offset, reason) in [(8, "incorrect data check"), (4, "incorrect length check")] {
            let mut data = stream(b"first");
            data.extend(stream(b"last"));
            let index = data.len() - offset;
            data[index] ^= 1;
            for capacity in [1, 64] {
                let reader = BufReader::with_capacity(capacity, data.as_slice());
                let mut decoder = ArchiveDecoder::new(reader).unwrap();
                let err = decoder.read_to_end(&mut Vec::new()).unwrap_err();
                assert_eq!(err.kind(), ErrorKind::InvalidData);
                assert_eq!(err.to_string(), reason);
            }
        }
    }

    #[test]
    fn distinguishes_corrupt_magic_from_incomplete_optional_fields() {
        for suffix in [b"junk".as_slice(), b"\x1f\x8b\x09\x00", b"\x1f\x8b\x08\x80"] {
            let mut data = stream(b"start");
            data.extend(suffix);
            let mut decoder = ArchiveDecoder::new(&data[..]).unwrap();
            assert_eq!(
                decoder.read_to_end(&mut Vec::new()).unwrap_err().kind(),
                ErrorKind::InvalidData
            );
        }
        for flag in [2, 4, 8, 16] {
            let mut data = PLAIN.to_vec();
            data[3] = flag;
            data.extend(b"ab");
            if flag == 2 {
                data.pop();
            }
            let err = ArchiveDecoder::new(&data[..]).err().unwrap();
            assert_eq!(archive_error_code(&err), "Z_BUF_ERROR");
        }
    }
}

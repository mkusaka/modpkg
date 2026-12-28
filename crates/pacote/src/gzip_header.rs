//! Discard gzip metadata without retaining attacker-controlled names or comments.
//! flate2 stores these fields and bounds each at 65535 bytes. Node's gunzip
//! consumes them through the NUL terminator without exposing them to tar.
use flate2::{CrcReader, bufread::DeflateDecoder};
use std::io::{self, BufRead, Error, ErrorKind, Read};

pub(super) type Member<R> = CrcReader<DeflateDecoder<R>>;

#[cfg(test)]
const PLAIN: &[u8] = &[31, 139, 8, 0, 0, 0, 0, 0, 0, 255];

// GzDecoder combines CRC and ISIZE mismatches into one error. Node's
// gunzip reports them separately and checks the checksum first.
pub(super) fn finish<R: BufRead>(member: Member<R>) -> io::Result<R> {
    let crc = member.crc().sum();
    let size = member.crc().amount();
    let mut reader = member.into_inner().into_inner();
    let checksum = (crc, "incorrect data check");
    let length = (size, "incorrect length check");
    for (expected, reason) in [checksum, length] {
        let mut bytes = [0; 4];
        reader.read_exact(&mut bytes)?;
        if u32::from_le_bytes(bytes) != expected {
            return Err(Error::new(ErrorKind::InvalidData, reason));
        }
    }
    Ok(reader)
}

pub(super) fn member<R: BufRead>(mut source: R) -> io::Result<Member<R>> {
    if let Some(header) = source.fill_buf()?.get(..10)
        && header[..4] == [31, 139, 8, 0]
    {
        source.consume(10);
        return Ok(CrcReader::new(DeflateDecoder::new(source)));
    }
    let mut reader = CrcReader::new(source);
    let invalid = |reason: &'static str| Error::new(ErrorKind::InvalidData, reason);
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
    Ok(CrcReader::new(DeflateDecoder::new(reader.into_inner())))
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

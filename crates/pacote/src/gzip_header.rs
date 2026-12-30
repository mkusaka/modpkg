//! Discard gzip metadata without retaining attacker-controlled names or comments.
//! flate2 stores these fields and bounds each at 65535 bytes. Node's gunzip
//! consumes them through the NUL terminator without exposing them to tar.
use flate2::{CrcReader, bufread::DeflateDecoder};
use std::io::{self, BufRead, Error, ErrorKind, Read};

// A dynamic code-length alphabet and a first repeat code occupy
// at most 17 + 19 * 3 + 7 + 2 bits.
type Input<R> = io::Chain<io::Cursor<[u8; 11]>, R>;
pub(super) type Member<R> = CrcReader<DeflateDecoder<Input<R>>>;

fn invalid(reason: &'static str) -> Error {
    Error::new(ErrorKind::InvalidData, reason)
}

// RFC 1951 sections 3.2.5-6. The first symbol of a gzip member cannot
// copy bytes from earlier output. zlib still waits for the entire distance
// (including extra bits) before reporting a missing history window.
fn first_distance(source: &mut impl Read, first: [u8; 2]) -> io::Result<()> {
    let bits = u16::from_le_bytes(first);
    let code = ((bits >> 3) as u8).reverse_bits();
    let (length, width) = if code >= 192 {
        (280 + u16::from(code - 192), 8)
    } else {
        (256 + u16::from(code >> 1), 7)
    };
    let extra = match length {
        256 => return Ok(()), // end of block
        257..=264 | 285 => 0,
        265..=284 => 1 + usize::from((length - 265) / 4),
        _ => return Err(invalid("invalid literal/length code")),
    };
    let start = 3 + width + extra;
    let mut word = u32::from(bits);
    let bytes = (start + 5).div_ceil(8);
    if bytes > 2 {
        let mut third = [0];
        source.read_exact(&mut third)?;
        word |= u32::from(third[0]) << 16;
    }
    let distance = ((word >> start) as u8).reverse_bits() >> 3;
    if distance >= 30 {
        return Err(invalid("invalid distance code"));
    }
    let extra = usize::from(distance / 2).saturating_sub(1);
    let needed = (start + 5 + extra).div_ceil(8);
    source.read_exact(&mut [0; 2][..needed - bytes])?;
    Err(invalid("invalid distance too far back"))
}

fn dynamic_counts(bytes: &[u8]) -> io::Result<usize> {
    // zlib waits for all 17 bits before checking HLIT and HDIST.
    if (bytes[0] >> 3) > 29 || (bytes[1] & 31) > 29 {
        return Err(invalid("too many length or distance symbols"));
    }
    Ok(4 + usize::from((bytes[1] >> 5) | ((bytes[2] & 1) << 3)))
}

fn check_alphabet(bytes: &[u8], count: usize) -> io::Result<(usize, bool)> {
    // RFC 1951 section 3.2.7. Every non-empty code-length alphabet
    // must fill the table of 128 seven-bit prefixes exactly once.
    let repeat = usize::from((bytes[2] >> 1) & 7);
    let mut lower = 0;
    let mut used = 0;
    let mut zero_only = true;
    for index in 0..count {
        let bit = 17 + index * 3;
        let byte = bit / 8;
        let mut bits = u16::from(bytes[byte]);
        if bit % 8 > 5 {
            bits |= u16::from(bytes[byte + 1]) << 8;
        }
        let width = usize::from((bits >> (bit % 8)) & 7);
        if width != 0 {
            zero_only &= index < 4;
            let slots = 128 >> width;
            used += slots;
            // The alphabet order is 16, 17, 18, then symbols below 16.
            // Shorter codes and equal-width lower symbols sort before 16.
            if width < repeat || (width == repeat && index >= 3) {
                lower += slots;
            }
        }
    }
    // zlib uses one-bit zero entries for an empty alphabet. It reads
    // every literal and distance length before checking symbol 256.
    if used == 0 {
        let literals = 257 + usize::from(bytes[0] >> 3);
        let distances = 1 + usize::from(bytes[1] & 31);
        let needed = (17 + count * 3 + literals + distances).div_ceil(8);
        return Ok((needed, false));
    }
    if used != 128 {
        return Err(invalid("invalid code lengths set"));
    }
    // A first code 16 has no previous length to repeat. zlib waits for
    // its two extra bits before diagnosing that error.
    let start = 17 + count * 3;
    if repeat == 0 {
        return Ok((start.div_ceil(8), zero_only));
    }
    let need = (start + repeat + 2).div_ceil(8);
    if bytes.len() >= need {
        let index = start / 8;
        let high = bytes.get(index + 1).copied().unwrap_or(0);
        let bits = u16::from_le_bytes([bytes[index], high]) >> (start % 8);
        let slot = usize::from((bits as u8).reverse_bits() >> 1);
        if (lower..lower + (128 >> repeat)).contains(&slot) {
            return Err(invalid("invalid bit length repeat"));
        }
    }
    Ok((need, zero_only))
}

// When only symbols 0, 16, 17 and 18 have nonzero widths, none can
// introduce a nonzero width, so there is no possible end-of-block code.
// RFC 1951 section 3.2.7: consume at most 316 widths to distinguish
// truncation or a bad repeat before reporting the missing end code.
fn zero_run_error(mut source: impl Read, count: usize) -> io::Result<&'static str> {
    let mut header = [0; 4];
    source.read_exact(&mut header)?;
    let total = 258 + usize::from(header[0] >> 3) + usize::from(header[1] & 31);
    let table = u16::from_le_bytes([header[2], header[3]]) >> 1;
    // Canonical symbol order, after check_alphabet validated the table.
    let widths = [table >> 9, table, table >> 3, table >> 6].map(|n| n & 7);
    let mut bits = u16::from(header[3] >> 5);
    let mut available = 3;
    let mut take = |count: u32| -> io::Result<usize> {
        if available < count {
            let mut byte = [0];
            source.read_exact(&mut byte)?;
            bits |= u16::from(byte[0]) << available;
            available += 8;
        }
        let value = bits & ((1 << count) - 1);
        bits >>= count;
        available -= count;
        Ok(usize::from(value))
    };
    // HCLEN may explicitly include unused symbols after the first four.
    for _ in 4..count {
        take(3)?;
    }
    let mut filled = 0;
    while filled < total {
        let mut code = 0;
        let mut symbol = None;
        // A complete alphabet of at most four symbols needs at most three bits.
        'decode: for width in 1..=3 {
            code = code * 2 + take(1)?;
            for (index, &length) in widths.iter().enumerate() {
                if length != width {
                    continue;
                }
                if code == 0 {
                    symbol = Some(index);
                    break 'decode;
                }
                code -= 1;
            }
        }
        let run = match symbol {
            Some(0) => 1,
            Some(1) => 3 + take(2)?,
            Some(2) => 3 + take(3)?,
            Some(3) => 11 + take(7)?,
            _ => return Ok("invalid code lengths set"),
        };
        if (symbol == Some(1) && filled == 0) || filled + run > total {
            return Ok("invalid bit length repeat");
        }
        filled += run;
    }
    Ok("invalid code -- missing end-of-block")
}

// flate2 reports a generic deflate error. At the first block boundary
// RFC 1951 gives us enough information for more specific zlib errors.
fn deflate<R: BufRead>(mut source: R) -> io::Result<Member<R>> {
    let mut prefix = io::Cursor::new([0; 11]);
    prefix.set_position(11);
    // RFC 1951 section 3.2.4. Empty non-final stored blocks leave the
    // stream byte-aligned with no history. Consume them iteratively so the
    // first data block still receives the same diagnostics after a flush.
    let first = loop {
        let first = *source.fill_buf()?.first().ok_or(ErrorKind::UnexpectedEof)?;
        let (start, last) = match (first >> 1) & 3 {
            0 => {
                source.read_exact(&mut prefix.get_mut()[6..7])?;
                (6, first & 1 != 0)
            }
            // Fixed symbols 256..=279 begin with 00000..=00101, and
            // 280..=287 begin with 11000. Leave literals on the fast path.
            1 if matches!(first.reverse_bits() & 31, 0..=5 | 24) => {
                let mut bytes = [0; 2];
                source.read_exact(&mut bytes)?;
                first_distance(&mut source, bytes)?;
                // A non-final empty fixed block takes ten bits. The next
                // three bits already identify a reserved or stored block.
                let next = bytes[1] >> 2;
                if first != 2 || bytes[1] & 3 != 0 || matches!(next & 6, 2 | 4) {
                    prefix.get_mut()[9..].copy_from_slice(&bytes);
                    prefix.set_position(9);
                    break first;
                }
                if next & 6 == 6 {
                    return Err(invalid("invalid block type"));
                }
                prefix.get_mut()[5..7].copy_from_slice(&bytes);
                (5, next & 1 != 0)
            }
            _ => break first,
        };
        let sizes = &mut prefix.get_mut()[7..];
        source.read_exact(sizes)?;
        let len = u16::from_le_bytes([sizes[0], sizes[1]]);
        let nlen = u16::from_le_bytes([sizes[2], sizes[3]]);
        if len != !nlen {
            return Err(invalid("invalid stored block lengths"));
        }
        if len != 0 || last {
            prefix.set_position(start);
            break first;
        }
    };
    match (first >> 1) & 3 {
        2 => {
            let window = source.fill_buf()?.get(..11);
            let ((need, zero_only), consumed, count) = if let Some(bytes) = window {
                let count = dynamic_counts(bytes)?;
                (check_alphabet(bytes, count)?, 0, count)
            } else {
                let bytes = prefix.get_mut();
                source.read_exact(&mut bytes[..3])?;
                let count = dynamic_counts(bytes)?;
                let len = (17 + 3 * count).div_ceil(8);
                source.read_exact(&mut bytes[3..len])?;
                (check_alphabet(&bytes[..len], count)?, len, count)
            };
            if need > 11 {
                // Only an empty alphabet exceeds the replay window. At most
                // 17 + 19 * 3 + 286 + 30 bits are needed for that error.
                source.read_exact(&mut [0; 49][..need - consumed])?;
                return Err(invalid("invalid code -- missing end-of-block"));
            }
            if consumed > 0 {
                let bytes = prefix.get_mut();
                if need > consumed {
                    source.read_exact(&mut bytes[consumed..need])?;
                    check_alphabet(&bytes[..need], count)?;
                }
                bytes.copy_within(..need, 11 - need);
                prefix.set_position((11 - need) as u64);
            }
            if zero_only {
                return Err(invalid(zero_run_error(prefix.chain(source), count)?));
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

    // npm/cli 7acc3775 node-tar parse.js via Node 24.24.0 gunzip.
    #[test]
    fn empty_fixed_block_exposes_the_following_header_at_bit_ten() {
        for capacity in [1, 2, 64] {
            let read = |payload: &[u8]| -> io::Result<Vec<u8>> {
                let data = [PLAIN, payload].concat();
                let reader = BufReader::with_capacity(capacity, data.as_slice());
                let mut decoded = Vec::new();
                ArchiveDecoder::new(reader)?.read_to_end(&mut decoded)?;
                Ok(decoded)
            };
            for (block, message) in [
                (&[2, 24][..], "invalid block type"),
                (&[2, 28], "invalid block type"),
                (&[2, 4, 0, 0, 0, 0], "invalid stored block lengths"),
                (&[2, 0, 0, 0, 255, 255, 7], "invalid block type"),
                (&[2, 1], "invalid distance too far back"),
            ] {
                let error = read(block).unwrap_err();
                assert_eq!(archive_error_code(&error), "Z_DATA_ERROR");
                assert_eq!(error.to_string(), message);
            }
            let valid = [2, 4, 1, 0, 254, 255, 97, 67, 190, 183, 232, 1, 0, 0, 0];
            for n in 1..6 {
                let error = read(&valid[..n]).unwrap_err();
                assert_eq!(archive_error_code(&error), "Z_BUF_ERROR");
            }
            assert_eq!(read(&valid).unwrap(), b"a");
            let mut flushed = vec![2, 0, 0, 0, 255, 255];
            flushed.extend_from_slice(&stream(b"after")[PLAIN.len()..]);
            assert_eq!(read(&flushed).unwrap(), b"after");
        }
    }

    // npm/cli 7acc3775 node-tar parse.js via Node 24.24.0 gunzip.
    #[test]
    fn empty_stored_flushes_keep_first_block_diagnostics() {
        let valid = stream(b"after");
        for capacity in [1, 4, 64] {
            for pad in [0, 8, 248] {
                let mut data = PLAIN.to_vec();
                for _ in 0..31 {
                    data.extend([pad, 0, 0, 255, 255]);
                }
                let read = |bytes: &[u8]| -> io::Result<Vec<u8>> {
                    let reader = BufReader::with_capacity(capacity, bytes);
                    let mut decoded = Vec::new();
                    ArchiveDecoder::new(reader)?.read_to_end(&mut decoded)?;
                    Ok(decoded)
                };
                let err = read(&data).unwrap_err();
                assert_eq!(archive_error_code(&err), "Z_BUF_ERROR");
                let start = data.len();
                for (block, message) in [
                    (&[7][..], "invalid block type"),
                    (&[1, 0, 0, 1, 0], "invalid stored block lengths"),
                    (&[27, 3], "invalid literal/length code"),
                    (&[27, 5], "invalid distance too far back"),
                    (&[253, 0, 0], "too many length or distance symbols"),
                ] {
                    data.extend_from_slice(block);
                    let err = read(&data).unwrap_err();
                    assert_eq!(archive_error_code(&err), "Z_DATA_ERROR");
                    assert_eq!(err.to_string(), message);
                    data.truncate(start);
                }
                data.extend_from_slice(&valid[PLAIN.len()..]);
                assert_eq!(read(&data).unwrap(), b"after");
            }
        }
    }

    // RFC 1951 sections 3.2.4-6. A nonempty stored block supplies
    // history to a subsequent fixed length/distance pair, even after a
    // flush. Node gunzip expands the final distance-one copy to three As.
    #[test]
    fn stored_history_survives_an_empty_flush() {
        let mut data = PLAIN.to_vec();
        data.extend([0, 0, 0, 255, 255]);
        data.extend([0, 1, 0, 254, 255, b'A']);
        data.extend([0, 0, 0, 255, 255]);
        data.extend([3, 2, 0]);
        let valid = stream(b"AAAA");
        data.extend_from_slice(&valid[valid.len() - 8..]);
        for capacity in [1, 5, 64] {
            let reader = BufReader::with_capacity(capacity, data.as_slice());
            let mut decoder = ArchiveDecoder::new(reader).unwrap();
            let mut output = Vec::new();
            decoder.read_to_end(&mut output).unwrap();
            assert_eq!(output, b"AAAA");
        }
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
            // Adjacent symbol 285 is valid, but has no history to copy.
            let mut data = PLAIN.to_vec();
            data.extend([27, 5]);
            let reader = BufReader::with_capacity(capacity, data.as_slice());
            let err = ArchiveDecoder::new(reader).err().unwrap();
            assert_eq!(err.to_string(), "invalid distance too far back");
        }
    }

    // npm/cli 7acc3775 node-tar parse.js delegates gzip to minizlib.
    // These first fixed blocks exercise Node zlib's distance diagnostics.
    #[test]
    fn fixed_distance_codes_wait_for_extra_bits_before_rejecting() {
        let cases: &[(&[u8], &str)] = &[
            (&[3, 62], "invalid distance code"),
            (&[3, 126], "invalid distance code"),
            (&[2, 2], "invalid distance too far back"),
            (&[3, 94, 0, 0], "invalid distance too far back"),
            (&[27, 0, 0], "invalid distance too far back"),
        ];
        for capacity in [1, 2, 64] {
            for &(block, reason) in cases {
                let mut data = PLAIN.to_vec();
                data.extend_from_slice(block);
                let reader = BufReader::with_capacity(capacity, data.as_slice());
                let err = ArchiveDecoder::new(reader).err().unwrap();
                assert_eq!(archive_error_code(&err), "Z_DATA_ERROR");
                assert_eq!(err.to_string(), reason);
                data.pop();
                let reader = BufReader::with_capacity(capacity, data.as_slice());
                let err = ArchiveDecoder::new(reader).err().unwrap();
                assert_eq!(archive_error_code(&err), "Z_BUF_ERROR");
            }
            // Symbol 256 ends an empty fixed block. Replay both prefix bytes.
            let mut data = PLAIN.to_vec();
            data.extend([3, 0]);
            data.extend([0; 8]);
            let reader = BufReader::with_capacity(capacity, data.as_slice());
            let mut decoder = ArchiveDecoder::new(reader).unwrap();
            assert_eq!(decoder.read_to_end(&mut Vec::new()).unwrap(), 0);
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
            data.extend([237, 253, 145, 0, 0, 0, 0, 0, 0, 0]);
            let reader = BufReader::with_capacity(capacity, data.as_slice());
            // Symbols 17 and 18 alone cannot encode an end-of-block length.
            let err = ArchiveDecoder::new(reader).err().unwrap();
            assert_eq!(archive_error_code(&err), "Z_BUF_ERROR");

            // Keep both counts at the limit with a complete empty block.
            // Symbols 18 and 1 encode 256 zeros, 1, 28 zeros, 1, 1, 29 zeros.
            let mut data = PLAIN.to_vec();
            data.extend([237, 253, 129, 0, 0, 0, 0, 0, 16, 252, 95, 27, 161, 4]);
            data.extend([0; 8]);
            let reader = BufReader::with_capacity(capacity, data.as_slice());
            let mut decoder = ArchiveDecoder::new(reader).unwrap();
            assert_eq!(decoder.read_to_end(&mut Vec::new()).unwrap(), 0);
        }
    }

    // npm/cli 7acc3775 node-tar parse.js delegates gzip to minizlib.
    // Node zlib waits for all lengths before diagnosing a missing end code.
    #[test]
    fn empty_alphabet_distinguishes_short_input_from_missing_end_code() {
        for (header, length) in [([5, 0, 0], 36), ([237, 253, 1], 49)] {
            let mut data = PLAIN.to_vec();
            data.extend(header);
            data.resize(PLAIN.len() + length, 0);
            for capacity in [1, 3, 10, 11, 64] {
                let failure = |bytes: &[u8]| {
                    let reader = BufReader::with_capacity(capacity, bytes);
                    ArchiveDecoder::new(reader).err().unwrap()
                };
                let short = failure(&data[..data.len() - 1]);
                assert_eq!(archive_error_code(&short), "Z_BUF_ERROR");
                let err = failure(&data);
                assert_eq!(archive_error_code(&err), "Z_DATA_ERROR");
                assert_eq!(err.to_string(), "invalid code -- missing end-of-block");
            }
        }
    }

    // npm/cli 7acc3775 node-tar parse.js delegates gzip to minizlib.
    // These streams agree through their first long zero run.
    #[test]
    fn zero_runs_distinguish_truncation_overflow_and_missing_end_code() {
        for capacity in [1, 2, 4, 6, 64] {
            let mut data = PLAIN.to_vec();
            data.extend([5, 0, 128, 36, 255]);
            let decode = |bytes: &[u8]| {
                let reader = BufReader::with_capacity(capacity, bytes);
                ArchiveDecoder::new(reader).err().unwrap()
            };
            assert_eq!(archive_error_code(&decode(&data)), "Z_BUF_ERROR");
            data.push(31);
            assert_eq!(decode(&data).to_string(), "invalid bit length repeat");
            data.truncate(PLAIN.len() + 4);
            data.extend([191, 27]);
            assert_eq!(
                decode(&data).to_string(),
                "invalid code -- missing end-of-block"
            );
            // Add trailing bytes to exercise the contiguous prefix path.
            data.extend([0; 8]);
            assert_eq!(
                decode(&data).to_string(),
                "invalid code -- missing end-of-block"
            );
        }
    }

    // RFC 1951 section 3.2.7 and npm/cli 7acc3775 node-tar parse.js.
    // Widths 0:1, 16:2, 17:3, 18:3 exercise all four canonical symbols.
    // The first 155 zeros come from runs of 138, 10, 6 and a single zero.
    #[test]
    fn mixed_zero_runs_observe_the_combined_literal_and_distance_limit() {
        for (last, reason) in [
            (157, "invalid code -- missing end-of-block"),
            (189, "invalid bit length repeat"),
        ] {
            let mut data = stream(b"first");
            data.extend_from_slice(PLAIN);
            data.extend([5, 0, 180, 229, 255, 189, last, 11]);
            for capacity in [1, 3, 5, 64] {
                let reader = BufReader::with_capacity(capacity, data.as_slice());
                let mut decoder = ArchiveDecoder::new(reader).unwrap();
                let mut bytes = Vec::new();
                let err = decoder.read_to_end(&mut bytes).unwrap_err();
                assert_eq!(bytes, b"first");
                assert_eq!(err.to_string(), reason);
            }
        }
    }

    // npm/cli 7acc3775 node-tar parse.js + Node zlib. Padding the
    // code-length alphabet with unused symbols changes the bit offset,
    // not the result of the zero runs.
    #[test]
    fn zero_runs_allow_explicit_unused_widths() {
        for (last, reason) in [
            (157, "invalid code -- missing end-of-block"),
            (189, "invalid bit length repeat"),
        ] {
            let raw = u64::from_le_bytes([5, 0, 180, 229, 255, 189, last, 11]);
            let bits = u128::from(raw);
            let header = bits & ((1 << 29) - 1);
            let body = bits >> 29;
            for extra in 0_u128..=15 {
                let start = 29 + 3 * extra;
                let word = header | (extra << 13) | (body << start);
                let length = (128 - word.leading_zeros()).div_ceil(8) as usize;
                let mut bytes = PLAIN.to_vec();
                bytes.extend_from_slice(&word.to_le_bytes()[..length]);
                for capacity in [1, 4, 64] {
                    let decode = |len| {
                        let reader = BufReader::with_capacity(capacity, &bytes[..len]);
                        ArchiveDecoder::new(reader).err().unwrap()
                    };
                    let short = decode(bytes.len() - 1);
                    assert_eq!(archive_error_code(&short), "Z_BUF_ERROR");
                    assert_eq!(decode(bytes.len()).to_string(), reason);
                }
            }
        }
    }

    // npm/cli 7acc3775 node-tar parse.js uses minizlib. Compare the
    // shortest and longest HCLEN fields, including split three-bit widths.
    #[test]
    fn dynamic_alphabets_reject_incomplete_and_oversubscribed_tables() {
        let cases: &[&[u8]] = &[
            &[5, 0, 2, 0],
            &[5, 0, 146, 0],
            &[5, 32, 36, 0],
            &[5, 224, 3, 0, 0, 0, 0, 0, 0, 0],
        ];
        for capacity in [1, 2, 3, 64] {
            for block in cases {
                let mut data = PLAIN.to_vec();
                data.extend_from_slice(block);
                let reader = BufReader::with_capacity(capacity, data.as_slice());
                let err = ArchiveDecoder::new(reader).err().unwrap();
                assert_eq!(archive_error_code(&err), "Z_DATA_ERROR");
                assert_eq!(err.to_string(), "invalid code lengths set");
                data.pop();
                let reader = BufReader::with_capacity(capacity, data.as_slice());
                let err = ArchiveDecoder::new(reader).err().unwrap();
                assert_eq!(archive_error_code(&err), "Z_BUF_ERROR");
            }
        }
    }

    // npm/cli 7acc3775 node-tar parse.js / minizlib. The first code
    // cannot repeat a previous code length, regardless of the bit alignment.
    #[test]
    fn first_repeat_needs_both_extra_bits() {
        let cases: &[&[u8]] = &[
            &[5, 0, 18, 0],
            &[5, 32, 18, 0, 0],
            &[5, 224, 19, 0, 0, 0, 0, 0, 0, 0],
        ];
        for capacity in [1, 2, 64] {
            for block in cases {
                let mut data = PLAIN.to_vec();
                data.extend_from_slice(block);
                let reader = BufReader::with_capacity(capacity, data.as_slice());
                let err = ArchiveDecoder::new(reader).err().unwrap();
                assert_eq!(archive_error_code(&err), "Z_DATA_ERROR");
                assert_eq!(err.to_string(), "invalid bit length repeat");
                data.pop();
                let reader = BufReader::with_capacity(capacity, data.as_slice());
                let err = ArchiveDecoder::new(reader).err().unwrap();
                assert_eq!(archive_error_code(&err), "Z_BUF_ERROR");
            }
        }
    }

    // The first ten bytes are identical. Symbol 16 (1111110) cannot
    // start the length list, while 18 (1111111) can start a zero run.
    // This exercises the entire 11-byte replay window in a later member.
    #[test]
    fn longest_dynamic_prefix_distinguishes_adjacent_repeat_codes() {
        let prefix = [5, 224, 143, 7, 0, 96, 20, 196, 32, 252];
        for capacity in [1, 2, 9, 10, 11, 64] {
            let mut data = stream(b"before");
            data.extend_from_slice(PLAIN);
            data.extend(prefix);
            let decode = |data: &[u8]| {
                let reader = BufReader::with_capacity(capacity, data);
                let mut decoder = ArchiveDecoder::new(reader).unwrap();
                let mut output = Vec::new();
                decoder.read_to_end(&mut output).map(|_| output)
            };
            assert_eq!(decode(&data).unwrap_err().kind(), ErrorKind::UnexpectedEof);
            data.push(0);
            assert_eq!(
                decode(&data).unwrap_err().to_string(),
                "invalid bit length repeat"
            );
            data.pop();
            // Two zero runs of 138 and 118, two widths of 1, then end-of-block.
            data.extend([255, 255, 117, 1]);
            data.extend([0; 8]);
            data.extend(stream(b"after"));
            assert_eq!(decode(&data).unwrap(), b"beforeafter");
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

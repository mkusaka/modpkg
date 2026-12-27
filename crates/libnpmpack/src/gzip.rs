//! Portable gzip for npm pack. Implements the level-9 lazy matching and
//! block decisions of Node v24.24.0 deps/zlib (deflate.c, trees.c and
//! contrib/optimizations/insert_string.h) in Rust. See LICENSE-gzip.
//! The compressed bytes determine both the reported integrity and shasum.
use flate2::Crc;
use std::io::{self, Write};
mod block;
mod huffman;
use block::{Token, Writer};
const WINDOW: usize = 32768;
const MASK: usize = WINDOW - 1;
const DISTANCE: usize = WINDOW - 262;
struct Dictionary {
    heads: Vec<usize>,
    links: Vec<usize>,
}
impl Dictionary {
    fn new() -> Self {
        Self {
            heads: vec![0; WINDOW],
            links: vec![0; WINDOW],
        }
    }
    fn slide(&mut self) {
        for index in self.heads.iter_mut().chain(&mut self.links) {
            *index = index.saturating_sub(WINDOW);
        }
    }
    // Chromium zlib uses the next four bytes to index its match chains.
    fn insert(&mut self, raw: &[u8], pos: usize, tail: u8) -> usize {
        if pos + 3 > raw.len() {
            return 0;
        }
        let key = u32::from_le_bytes([
            raw[pos],
            raw[pos + 1],
            raw[pos + 2],
            raw.get(pos + 3).copied().unwrap_or(tail),
        ]);
        let slot = (key.wrapping_add(1).wrapping_mul(66521) >> 16) as usize & MASK;
        let prev = std::mem::replace(&mut self.heads[slot], pos);
        self.links[pos & MASK] = prev;
        prev
    }
    fn search(
        &self,
        raw: &[u8],
        pos: usize,
        mut candidate: usize,
        previous: usize,
    ) -> (usize, usize) {
        let end = 258.min(raw.len() - pos);
        let mut best = previous.max(2);
        if best >= end || pos - candidate > DISTANCE {
            return (0, 0);
        }
        let mut result = (0, 0);
        let limit = pos.saturating_sub(DISTANCE);
        for _ in 0..if previous >= 32 { 1024 } else { 4096 } {
            if candidate == 0 {
                break;
            }
            if raw[candidate + best] == raw[pos + best] && raw[candidate] == raw[pos] {
                let mut len = 1;
                while len < end && raw[candidate + len] == raw[pos + len] {
                    len += 1;
                }
                if len > best {
                    best = len;
                    result = (len, pos - candidate);
                    if best == end {
                        break;
                    }
                }
            }
            candidate = self.links[candidate & MASK];
            if candidate <= limit {
                break;
            }
        }
        if result.0 == 3 && result.1 > 4096 {
            (0, 0)
        } else {
            result
        }
    }
}

const LOOKAHEAD: usize = 262;
const BLOCK_LIMIT: usize = 16383;
pub(super) struct Encoder {
    out: Writer,
    dict: Dictionary,
    tokens: Vec<Token>,
    window: Vec<u8>,
    cursor: usize,
    end: usize,
    start: Option<usize>,
    pending: Option<(usize, usize)>,
    crc: Crc,
}
impl Encoder {
    pub fn new() -> Self {
        let mut out = Writer::default();
        // mtime 0, maximum compression, portable OS byte.
        out.bytes
            .extend_from_slice(&[31, 139, 8, 0, 0, 0, 0, 0, 2, 255]);
        Self {
            out,
            dict: Dictionary::new(),
            tokens: Vec::new(),
            window: vec![0; 2 * WINDOW],
            cursor: 0,
            end: 0,
            start: Some(0),
            pending: None,
            crc: Crc::new(),
        }
    }
    fn block(&mut self, last: bool) {
        // An uncompressed block is available only while its source is resident.
        block::emit(
            &mut self.out,
            &self.tokens,
            self.start.map(|i| &self.window[i..self.cursor]),
            last,
        );
        self.tokens.clear();
        self.start = Some(self.cursor);
    }
    fn slide(&mut self) {
        self.window.copy_within(WINDOW..self.end, 0);
        self.dict.slide();
        self.cursor -= WINDOW;
        self.end -= WINDOW;
        self.start = self.start.and_then(|s| s.checked_sub(WINDOW));
    }
    fn consume(&mut self, last: bool) {
        while self.cursor < self.end && (last || self.end - self.cursor >= LOOKAHEAD) {
            if self.cursor >= WINDOW + DISTANCE {
                self.slide();
            }
            let raw = &self.window[..self.end];
            let tail = self.window.get(self.end).copied().unwrap_or(0);
            let pos = self.cursor;
            let (len, dist) = self.pending.take().unwrap_or_else(|| {
                let candidate = self.dict.insert(raw, pos, tail);
                self.dict.search(raw, pos, candidate, 0)
            });
            if len > 0 {
                let head = self.dict.insert(raw, pos + 1, tail);
                let next = self.dict.search(raw, pos + 1, head, len);
                if next.0 > len {
                    self.pending = Some(next);
                    self.tokens.push(Token::literal(raw[pos]));
                    self.cursor += 1;
                } else {
                    self.tokens.push(Token::copy(len, dist));
                    for i in pos + 2..pos + len {
                        self.dict.insert(raw, i, tail);
                    }
                    self.cursor += len;
                }
            } else {
                self.tokens.push(Token::literal(raw[pos]));
                self.cursor += 1;
            }
            if self.tokens.len() == BLOCK_LIMIT && (self.cursor < self.end || len > 0) {
                self.block(false);
            }
        }
    }
    pub fn finish(mut self) -> Vec<u8> {
        self.consume(true);
        self.block(true);
        self.out.align();
        self.out
            .bytes
            .extend_from_slice(&self.crc.sum().to_le_bytes());
        self.out
            .bytes
            .extend_from_slice(&self.crc.amount().to_le_bytes());
        self.out.bytes
    }
}
impl Write for Encoder {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        let n = data.len().min(self.window.len() - self.end);
        self.window[self.end..self.end + n].copy_from_slice(&data[..n]);
        self.crc.update(&data[..n]);
        self.end += n;
        if self.end == self.window.len() {
            self.consume(false);
            if self.end == self.window.len() {
                self.slide();
            }
        }
        Ok(n)
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    // Node v24.24.0 gzipSync at level 9, with node-tar's portable OS byte.
    // Exercise literal limits, window slides and both low and high entropy.
    #[test]
    fn node_portable_archives() {
        for (size, alphabet, digest) in [
            (0, 1, "89892054d65b8b0dd6a081b33a97b6f2bd1fa267"),
            (116, 2, "62dfdd7930c8e93a3a49580f9cbdfdc4a42057d0"),
            (16383, 256, "e97f7e6bdfe0b8d37b217f76ada1956bd2048a92"),
            (16384, 128, "20d53e676d5c73811e81335c87c138ac34b84bb8"),
            (65274, 12, "ec943c4a120a321fea3c2ab8aa5d0b111364c91d"),
            (65535, 6, "5015a086893c15df39bf5c61f01f6a68f0d89d79"),
            (65536, 32, "318a6eb67472dc15c29109f9a52b25df0e9f67f6"),
            (131073, 16, "01a14fdd016b258a1f7d83b9e3b25283f8469614"),
            (262144, 256, "e06499a60bb69bae587ca09b87462a55f6b29f57"),
            (333333, 1, "35f1d7381edc4cf51b45c8e2d709abbef0df23f3"),
        ] {
            let mut seed = 777u32;
            let input: Vec<_> = (0..size)
                .map(|_| {
                    seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                    ((seed >> 24) % alphabet) as u8
                })
                .collect();
            for chunk in [511, 65537] {
                let mut encoder = Encoder::new();
                for part in input.chunks(chunk) {
                    encoder.write_all(part).unwrap();
                }
                let data = encoder.finish();
                let mut decoded = vec![];
                flate2::read::GzDecoder::new(data.as_slice())
                    .read_to_end(&mut decoded)
                    .unwrap();
                assert_eq!(decoded.len(), size);
                assert!(decoded == input);
                let hash = modpkg_ssri::from_data(&data, "sha1").unwrap();
                let actual: String = hash.digest.iter().map(|b| format!("{b:02x}")).collect();
                assert_eq!(actual, digest, "{size} bytes, chunk {chunk}");
            }
        }
    }
}

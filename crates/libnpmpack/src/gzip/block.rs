use super::huffman::{codes, lengths};
#[derive(Default)]
pub(super) struct Writer {
    pub bytes: Vec<u8>,
    buf: u32,
    used: u8,
}
impl Writer {
    fn put(&mut self, bits: u16, count: u8) {
        self.buf |= u32::from(bits) << self.used;
        self.used += count;
        while self.used >= 8 {
            self.bytes.push(self.buf as u8);
            self.buf >>= 8;
            self.used -= 8;
        }
    }
    pub fn align(&mut self) {
        if self.used > 0 {
            self.put(0, 8 - self.used);
        }
    }
    fn code(&mut self, (bits, w): (u16, u8)) {
        self.put(bits, w);
    }
    fn bits(&self) -> usize {
        self.bytes.len() * 8 + self.used as usize
    }
    fn append(&mut self, other: Self) {
        for b in other.bytes {
            self.put(b as u16, 8);
        }
        self.put(other.buf as u16, other.used);
    }
}
const SEQUENCE: [usize; 19] = [
    16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
];
fn runs(mut lens: &[u8], result: &mut Vec<(usize, u16, u8)>) {
    while let Some(&first) = lens.first() {
        let mut n = lens.iter().take_while(|&&x| x == first).count();
        lens = &lens[n..];
        if first != 0 {
            result.push((first as usize, 0, 0));
            n -= 1;
        }
        while n >= 3 {
            let (sym, min, max, width) = if first != 0 {
                (16, 3, 6, 2)
            } else if n <= 10 {
                (17, 3, 10, 3)
            } else {
                (18, 11, 138, 7)
            };
            let len = n.min(max);
            result.push((sym, (len - min) as u16, width));
            n -= len;
        }
        for _ in 0..n {
            result.push((first as usize, 0, 0));
        }
    }
}
fn header(bits: &mut Writer, ll: &[u8], dd: &[u8]) {
    let mut rle = vec![];
    runs(ll, &mut rle);
    runs(dd, &mut rle);
    let mut freq = [0usize; 19];
    for &(s, _, _) in &rle {
        freq[s] += 1;
    }
    let mut widths = lengths(&freq, 7);
    widths.resize(19, 0);
    let n = (SEQUENCE.iter().rposition(|&i| widths[i] > 0).unwrap() + 1).max(4);
    bits.put((ll.len() - 257) as u16, 5);
    bits.put((dd.len() - 1) as u16, 5);
    bits.put((n - 4) as u16, 4);
    for &i in &SEQUENCE[..n] {
        bits.put(widths[i] as u16, 3);
    }
    let alphabet = codes(&widths);
    for (s, x, w) in rle {
        bits.code(alphabet[s]);
        bits.put(x, w);
    }
}

const LENGTH: [usize; 29] = [
    3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131,
    163, 195, 227, 258,
];
const DIST: [usize; 30] = [
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
    2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
];
pub(super) struct Token {
    sym: usize,
    offset: usize,
    len: usize,
    dist: usize,
}
impl Token {
    pub fn literal(byte: u8) -> Self {
        Self {
            sym: byte as usize,
            offset: 0,
            len: 0,
            dist: 0,
        }
    }
    pub fn copy(len: usize, dist: usize) -> Self {
        let sym = 256 + LENGTH.partition_point(|&l| l <= len);
        let offset = DIST.partition_point(|&d| d <= dist) - 1;
        Self {
            sym,
            offset,
            len,
            dist,
        }
    }
}
fn encode(tokens: &[Token], dynamic: bool) -> Writer {
    let mut bits = Writer::default();
    let (ll, dd) = if dynamic {
        let mut literals = [0usize; 286];
        literals[256] = 1;
        let mut distances = [0usize; 30];
        for t in tokens {
            literals[t.sym] += 1;
            if t.len > 0 {
                distances[t.offset] += 1;
            }
        }
        let ll = lengths(&literals, 15);
        let dd = lengths(&distances, 15);
        header(&mut bits, &ll, &dd);
        (ll, dd)
    } else {
        let mut ll = vec![8; 288];
        ll[144..256].fill(9);
        ll[256..280].fill(7);
        (ll, vec![5; 32])
    };
    let literals = codes(&ll);
    let distances = codes(&dd);
    for t in tokens {
        bits.code(literals[t.sym]);
        if t.len > 0 {
            let i = t.sym - 257;
            let extra = if i == 28 {
                0
            } else {
                (i / 4).saturating_sub(1)
            };
            bits.put((t.len - LENGTH[i]) as u16, extra as u8);
            bits.code(distances[t.offset]);
            bits.put(
                (t.dist - DIST[t.offset]) as u16,
                (t.offset / 2).saturating_sub(1) as u8,
            );
        }
    }
    bits.code(literals[256]);
    bits
}
pub(super) fn emit(out: &mut Writer, tokens: &[Token], raw: Option<&[u8]>, last: bool) {
    let fixed = encode(tokens, false);
    let dynamic = encode(tokens, true);
    let size = |w: &Writer| (w.bits() + 3).div_ceil(8);
    out.put(u16::from(last), 1);
    if let Some(raw) = raw
        && raw.len() <= 65535
        && raw.len() + 4 <= size(&fixed).min(size(&dynamic))
    {
        out.put(0, 2);
        out.align();
        out.put(raw.len() as u16, 16);
        out.put(!(raw.len() as u16), 16);
        out.bytes.extend_from_slice(raw);
    } else if size(&fixed) <= size(&dynamic) {
        out.put(1, 2);
        out.append(fixed);
    } else {
        out.put(2, 2);
        out.append(dynamic);
    }
}

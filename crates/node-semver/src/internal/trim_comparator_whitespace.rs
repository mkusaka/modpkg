//! Port of node-semver/internal/trim-comparator-whitespace.js.
//! Determine match boundaries only. Parsing and validation happen afterwards.
use super::constants::{MAX_LENGTH, whitespace};
use std::borrow::Cow;

const BUILD: usize = MAX_LENGTH - 6;

struct Scanner<'a> {
    input: &'a str,
    runs: [std::ops::Range<usize>; 2],
    #[cfg(test)]
    reads: usize,
}
fn prefix(c: char) -> bool {
    c == 'v' || c == '=' || whitespace(c)
}
fn version_start(c: char) -> bool {
    c.is_ascii_digit() || matches!(c, 'x' | 'X' | '*')
}
impl Scanner<'_> {
    fn at(&mut self, i: usize) -> char {
        #[cfg(test)]
        {
            self.reads += 1;
        }
        self.input[i..].chars().next().unwrap_or('\0')
    }
    fn digits(&mut self, i: usize, limit: usize) -> usize {
        if !self.at(i).is_ascii_digit() {
            return i;
        }
        for run in &self.runs {
            if run.contains(&i) {
                return run.end.min(i + limit);
            }
        }
        let mut end = i + 1;
        while self.at(end).is_ascii_digit() {
            end += 1
        }
        self.runs.rotate_right(1);
        self.runs[0] = i..end;
        end.min(i + limit)
    }
    fn number(&mut self, i: usize, loose: bool) -> usize {
        if !loose && self.at(i) == '0' {
            return i + 1;
        }
        self.digits(i, MAX_LENGTH + usize::from(!loose))
    }
    fn identifier(&mut self, i: usize, build: bool, loose: bool) -> usize {
        let start = if build {
            i
        } else {
            let pos = self.digits(i, MAX_LENGTH);
            let c = self.at(pos);
            if !c.is_ascii_alphabetic() && c != '-' {
                return self.number(i, loose);
            }
            pos + 1
        };
        let mut end = start;
        while end - start < BUILD {
            let c = self.at(end);
            if !c.is_ascii_alphanumeric() && c != '-' {
                break;
            }
            end += 1;
        }
        end
    }
    fn suffix(&mut self, i: usize, build: bool, loose: bool) -> usize {
        let marker = self.at(i) == if build { '+' } else { '-' };
        if !marker && (build || !loose) {
            return i;
        }
        let start = i + usize::from(marker);
        let mut end = self.identifier(start, build, loose);
        if end == start {
            if build || !loose || !marker {
                return i;
            }
            end = self.identifier(i, false, true)
        }
        while self.at(end) == '.' {
            let next = self.identifier(end + 1, build, loose);
            if next == end + 1 {
                break;
            }
            end = next;
        }
        end
    }
    fn version(&mut self, start: usize, loose: bool) -> usize {
        let mut end = start;
        for n in 0..3 {
            if n != 0 && self.at(end) != '.' {
                return if loose { start } else { end };
            }
            let pos = end + usize::from(n != 0);
            let next = if !loose && matches!(self.at(pos), 'x' | 'X' | '*') {
                pos + 1
            } else {
                self.number(pos, loose)
            };
            if next == pos {
                return if loose { start } else { end };
            }
            end = next;
        }
        let pre = self.suffix(end, false, loose);
        self.suffix(pre, true, loose)
    }
    fn removable(&mut self, mut pos: usize) -> Option<std::ops::Range<usize>> {
        let c = self.at(pos);
        if whitespace(c) {
            pos += c.len_utf8()
        }
        if matches!(self.at(pos), '<' | '>') {
            pos += 1
        }
        if self.at(pos) == '=' {
            pos += 1
        }
        let c = self.at(pos);
        whitespace(c).then_some(pos..pos + c.len_utf8())
    }
}
fn scan(input: &str) -> (Cow<'_, str>, usize) {
    let mut s = Scanner {
        input,
        runs: [0..0, 0..0],
        #[cfg(test)]
        reads: 0,
    };
    let mut out = String::new();
    let mut from = 0;
    let mut i = 0;
    while i < input.len() {
        let start = i;
        let ch = s.at(i);
        if matches!(ch, '<' | '>') {
            i += 1
        } else if !prefix(ch) && !version_start(ch) {
            i += ch.len_utf8();
            continue;
        }
        loop {
            let c = s.at(i);
            if !prefix(c) {
                break;
            }
            i += c.len_utf8();
        }
        if !version_start(s.at(i)) {
            continue;
        }
        if let Some(gap) = s.removable(start) {
            out.push_str(&input[from..gap.start]);
            from = gap.end;
        }
        let end = s.version(i, true);
        i = if end == i { s.version(i, false) } else { end };
    }
    #[cfg(test)]
    let reads = s.reads;
    #[cfg(not(test))]
    let reads = 0;
    if from == 0 {
        (Cow::Borrowed(input), reads)
    } else {
        out.push_str(&input[from..]);
        (Cow::Owned(out), reads)
    }
}
pub fn trim_comparator_whitespace(input: &str) -> Cow<'_, str> {
    if !input.contains(whitespace) {
        return Cow::Borrowed(input);
    }
    scan(input).0
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn independent_scan_state() {
        let mut active = Scanner {
            input: ">= 123.4.5",
            runs: [0..0, 0..0],
            reads: 0,
        };
        assert_eq!(active.digits(3, MAX_LENGTH), 6);
        let runs = active.runs.clone();
        let reads = active.reads;
        assert_eq!(trim_comparator_whitespace("> 1.2.3"), ">1.2.3");
        assert_eq!(active.runs, runs);
        assert_eq!(active.reads, reads);
        assert_eq!(trim_comparator_whitespace("< 2.0.0"), "<2.0.0");
        assert_eq!(active.digits(4, MAX_LENGTH), 6);
    }

    #[test]
    fn digit_lookahead_is_linear() {
        let failed = format!("{}.1.x ", "0".repeat(MAX_LENGTH));
        for input in ["0".repeat(4096), format!("{}< 1.2.3", failed.repeat(16))] {
            let (result, reads) = scan(&input);
            assert_eq!(result, input.replace("< ", "<"));
            assert!(
                reads <= input.len() * 40,
                "{reads} reads for {} bytes",
                input.len()
            );
        }
    }
}

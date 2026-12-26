use crate::{
    Error::{self, InvalidVersion},
    Options,
};
use std::{cmp::Ordering, fmt};

const MAX_SAFE_INTEGER: u64 = 9_007_199_254_740_991;
#[derive(Debug, Clone)]
pub struct SemVer {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
    pub prerelease: Vec<String>,
    pub build: Vec<String>,
}
pub(crate) fn number(s: &str, loose: bool) -> Result<u64, Error> {
    if !s.bytes().all(|b| b.is_ascii_digit()) || (!loose && s.len() > 1 && s.starts_with('0')) {
        return Err(InvalidVersion);
    }
    s.parse()
        .ok()
        .filter(|n| *n <= MAX_SAFE_INTEGER)
        .ok_or(InvalidVersion)
}
fn identifiers(s: &str, pre: bool, loose: bool) -> Result<Vec<String>, Error> {
    s.split('.')
        .map(|part| {
            if part.is_empty() || !part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
                return Err(InvalidVersion);
            }
            if pre && part.bytes().all(|b| b.is_ascii_digit()) {
                if !loose && part.len() > 1 && part.starts_with('0') {
                    return Err(InvalidVersion);
                }
                if let Ok(n) = number(part, true)
                    && n < MAX_SAFE_INTEGER
                {
                    return Ok(n.to_string());
                }
            }
            Ok(part.to_owned())
        })
        .collect()
}
impl SemVer {
    pub fn parse(s: &str) -> Result<Self, Error> {
        Self::parse_with(s, Options::default())
    }
    pub fn parse_with(s: &str, o: Options) -> Result<Self, Error> {
        if s.len() > 256 {
            return Err(InvalidVersion);
        }
        let s = s.trim();
        let s = if o.loose {
            s.trim_start_matches(['v', '=', ' '])
        } else {
            s.strip_prefix('v').unwrap_or(s)
        };
        let (s, build) = match s.split_once('+') {
            Some((v, b)) => (v, identifiers(b, false, o.loose)?),
            None => (s, vec![]),
        };
        let mut parts = s.splitn(3, '.');
        let major = number(parts.next().ok_or(InvalidVersion)?, o.loose)?;
        let minor = number(parts.next().ok_or(InvalidVersion)?, o.loose)?;
        let tail = parts.next().ok_or(InvalidVersion)?;
        let (patch, pre) = tail.split_at(tail.bytes().take_while(u8::is_ascii_digit).count());
        let patch = number(patch, o.loose)?;
        let prerelease = if pre.is_empty() {
            vec![]
        } else {
            identifiers(
                pre.strip_prefix('-')
                    .filter(|rest| !o.loose || !rest.is_empty())
                    .or(o.loose.then_some(pre))
                    .ok_or(InvalidVersion)?,
                true,
                o.loose,
            )?
        };
        Ok(Self {
            major,
            minor,
            patch,
            prerelease,
            build,
        })
    }
    pub fn core(&self) -> [u64; 3] {
        [self.major, self.minor, self.patch]
    }
    pub fn compare_build(&self, other: &Self) -> Ordering {
        self.cmp(other)
            .then_with(|| cmp_ids(&self.build, &other.build))
    }
}
impl fmt::Display for SemVer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)?;
        if !self.prerelease.is_empty() {
            write!(f, "-{}", self.prerelease.join("."))?;
        }
        Ok(())
    }
}
fn cmp_ids(a: &[String], b: &[String]) -> Ordering {
    for (l, r) in a.iter().zip(b) {
        let numeric = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
        let ord = match (numeric(l), numeric(r)) {
            (true, true) => l
                .parse::<f64>()
                .unwrap()
                .total_cmp(&r.parse::<f64>().unwrap()),
            (true, false) => Ordering::Less,
            (false, true) => Ordering::Greater,
            (false, false) => l.cmp(r),
        };
        if ord != Ordering::Equal {
            return ord;
        }
    }
    a.len().cmp(&b.len())
}
impl PartialEq for SemVer {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}
impl Eq for SemVer {}
impl PartialOrd for SemVer {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for SemVer {
    fn cmp(&self, other: &Self) -> Ordering {
        let a = &self.prerelease;
        let b = &other.prerelease;
        self.core()
            .cmp(&other.core())
            .then(a.is_empty().cmp(&b.is_empty()))
            .then_with(|| cmp_ids(a, b))
    }
}

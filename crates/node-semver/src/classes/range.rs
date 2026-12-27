use crate::internal::lrucache::LruCache;
use crate::{
    Comparator,
    Error::{self, InvalidRange},
    Options, SemVer,
    classes::{comparator::split_operator, semver::number},
};
use std::{cell::RefCell, fmt, sync::Arc};
type Group = Arc<[Comparator]>;
type Cache = LruCache<(Options, Arc<str>), Group>;
thread_local! {
    static CACHE:RefCell<Cache>=RefCell::new(Cache::new());
}

fn parsed_group(raw: &str, options: Options) -> Result<Group, Error> {
    // Do not retain unusually large untrusted inputs in worker-local caches.
    if raw.len() > 1024 {
        return parse_range(raw, options).map(Arc::from);
    }
    let key = (options, Arc::from(raw));
    CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        if let Some(group) = cache.get(&key) {
            return Ok(group.clone());
        }
        let group: Group = parse_range(raw, options)?.into();
        cache.set(key, Some(group.clone()));
        Ok(group)
    })
}

#[derive(Debug, Clone)]
pub struct Range {
    pub raw: String,
    pub set: Vec<Group>,
    pub options: Options,
    formatted: std::sync::OnceLock<String>,
}

impl Range {
    pub fn formatted(&self) -> Option<&str> {
        self.formatted.get().map(String::as_str)
    }
    pub fn format(&self) -> &str {
        self.formatted.get_or_init(|| self.to_string())
    }

    pub fn parse(s: &str) -> Result<Self, Error> {
        Self::parse_with(s, Options::default())
    }
    pub fn parse_with(s: &str, options: Options) -> Result<Self, Error> {
        let mut set = Vec::new();
        let raw = s
            .split(crate::internal::constants::whitespace)
            .filter(|v| !v.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
        for group in raw.split("||") {
            let group = parsed_group(
                group.trim_matches(crate::internal::constants::whitespace),
                options,
            )?;
            if !group.is_empty() {
                set.push(group);
            }
        }
        if set.is_empty() {
            return Err(Error::InvalidRangeInput(raw));
        }
        if set.len() > 1 {
            if let Some(any) = set.iter().find(|g| g[0].semver.is_none()) {
                set = vec![any.clone()];
            } else if set.iter().any(|g| g[0].to_string() != "<0.0.0-0") {
                set.retain(|g| g[0].to_string() != "<0.0.0-0");
            } else {
                set.truncate(1);
            }
        }
        Ok(Self {
            set,
            options,
            raw,
            formatted: Default::default(),
        })
    }
    pub fn test(&self, v: &SemVer) -> bool {
        self.set.iter().any(|g| {
            g.iter().all(|c| c.test(v))
                && (self.options.include_prerelease
                    || v.prerelease.is_empty()
                    || g.iter()
                        .filter_map(|c| c.semver.as_ref())
                        .any(|target| !target.prerelease.is_empty() && target.core() == v.core()))
        })
    }
    pub fn try_intersects(&self, other: Option<&Self>) -> Result<bool, Error> {
        Ok(self.intersects(other.ok_or(Error::MissingRange)?))
    }
    pub fn intersects(&self, other: &Self) -> bool {
        let compatible = |a: &[Comparator], b: &[Comparator]| {
            a.iter()
                .all(|x| b.iter().all(|y| x.intersects(y, self.options)))
        };
        let satisfiable = |a: &[Comparator]| {
            a.iter()
                .enumerate()
                .all(|(i, x)| a[..i].iter().all(|y| x.intersects(y, self.options)))
        };
        self.set
            .iter()
            .any(|a| satisfiable(a) && other.set.iter().any(|b| satisfiable(b) && compatible(a, b)))
    }
}
impl fmt::Display for Range {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (i, g) in self.set.iter().enumerate() {
            if i > 0 {
                f.write_str("||")?;
            }
            for (j, c) in g.iter().enumerate() {
                if j > 0 {
                    f.write_str(" ")?;
                }
                write!(f, "{c}")?;
            }
        }
        Ok(())
    }
}

// Number of concrete components before the first wildcard.
struct Partial {
    version: SemVer,
    precision: usize,
}
impl Partial {
    fn parse(s: &str, o: Options, plain_xrange: bool) -> Result<Self, Error> {
        if let Ok(version) = SemVer::parse_with(s, o) {
            return Ok(Self {
                version,
                precision: 3,
            });
        }
        let s = s.trim_start_matches(['v', '=']);
        let mut digits = [0; 3];
        let mut precision = 0;
        let mut parts = s.splitn(3, '.');
        for (idx, part) in parts.by_ref().enumerate() {
            let part = if idx == 2 {
                let width = match part.as_bytes().first() {
                    Some(b'x' | b'X' | b'*') => 1,
                    _ => part.bytes().take_while(u8::is_ascii_digit).count(),
                };
                let (patch, suffix) = part.split_at(width);
                // XRANGEPLAIN accepts prerelease suffixes on wildcard patches.
                // Validate the suffix even though expansion drops it.
                if !suffix.is_empty() {
                    SemVer::parse_with(&format!("0.0.0{suffix}"), o)?;
                }
                patch
            } else {
                part
            };
            if matches!(part, "x" | "X" | "*") {
                continue;
            }
            // Only replaceXRange enforces invalidXRangeOrder. Tildes,
            // carets and hyphens expand up to the first wildcard.
            if idx != precision && !plain_xrange {
                number(part, o.loose)?;
                continue;
            }
            if idx != precision || idx >= 2 {
                return Err(InvalidRange);
            }
            digits[idx] = number(part, o.loose)?;
            precision += 1;
        }
        Ok(Self {
            version: SemVer {
                options: o,
                major: digits[0],
                minor: digits[1],
                patch: 0,
                prerelease: vec![],
                build: vec![],
            },
            precision,
        })
    }
    fn next(&self, precision: usize) -> String {
        let [a, b, c] = self.version.core();
        match precision {
            1 => format!("{}.0.0", a + 1),
            2 => format!("{a}.{}.0", b + 1),
            _ => format!("{a}.{b}.{}", c + 1),
        }
    }
    fn lower(&self, o: Options) -> String {
        format!(
            ">={}{}",
            self.version,
            if o.include_prerelease && self.version.prerelease.is_empty() {
                "-0"
            } else {
                ""
            }
        )
    }
}
fn hyphen_replace(a: &str, b: &str, o: Options) -> Result<Vec<String>, Error> {
    let lo = Partial::parse(a, o, false)?;
    let hi = Partial::parse(b, o, false)?;
    let mut out = vec![];
    if lo.precision > 0 {
        out.push(lo.lower(o));
    }
    if hi.precision > 0 {
        if hi.precision < 3 || (o.include_prerelease && hi.version.prerelease.is_empty()) {
            out.push(format!("<{}-0", hi.next(hi.precision)));
        } else {
            out.push(format!("<={}", hi.version));
        }
    }
    Ok(out)
}
fn expand(token: &str, o: Options) -> Result<Vec<String>, Error> {
    let (op, s) = if let Some(rest) = token.strip_prefix('^') {
        ("^", rest)
    } else if let Some(rest) = token.strip_prefix('~') {
        ("~", rest.strip_prefix('>').unwrap_or(rest))
    } else {
        split_operator(token)
    };
    let s = if matches!(op, "^" | "~") {
        s.trim_start_matches(['v', '='])
    } else {
        s
    };
    let p = Partial::parse(s, o, !matches!(op, "^" | "~"))?;
    let v = &p.version;
    if p.precision == 0 {
        return Ok(if matches!(op, ">" | "<") {
            vec!["<0.0.0-0".to_owned()]
        } else {
            vec![]
        });
    }
    if matches!(op, "^" | "~") || (op.is_empty() && p.precision < 3) {
        let idx = match op {
            "^" => {
                if v.major > 0 {
                    1
                } else if v.minor > 0 {
                    2
                } else {
                    3
                }
            }
            "~" => 2,
            _ => p.precision,
        }
        .min(p.precision);
        let lo = if p.precision < 3 {
            p.lower(o)
        } else {
            format!(">={v}")
        };
        return Ok(vec![lo, format!("<{}-0", p.next(idx))]);
    }
    if p.precision == 3 {
        // The >=0.0.0 wildcard check precedes comparator normalization.
        return Ok(vec![token.to_owned()]);
    }
    let z = if o.include_prerelease { "-0" } else { "" };
    Ok(vec![match op {
        ">" => format!(">={}{z}", p.next(p.precision)),
        "<=" => format!("<{}-0", p.next(p.precision)),
        "<" => format!("<{v}-0"),
        _ => p.lower(o),
    }])
}
fn parse_range(s: &str, o: Options) -> Result<Vec<Comparator>, Error> {
    let normalized = s.trim_matches(crate::internal::constants::whitespace);
    let stripped;
    let normalized = if normalized.contains('+') {
        stripped = normalized
            .split(' ')
            .map(|w| {
                w.split_once('+').map_or(w, |(v, b)| {
                    if b.split('.').any(|part| {
                        part.is_empty()
                            || !part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
                    }) {
                        w
                    } else {
                        v
                    }
                })
            })
            .collect::<Vec<_>>()
            .join(" ");
        stripped.as_str()
    } else {
        normalized
    };
    let normalized = crate::trim_comparator_whitespace(normalized);
    crate::debug(format_args!("comparator trim {normalized}"));
    let words: Vec<_> = normalized.split(' ').collect();
    let mut list = vec![];
    let mut valid = normalized.is_empty();
    if let [from, "-", to] = words.as_slice()
        && let Ok(expanded) = hyphen_replace(from, to, o)
    {
        list = expanded;
        valid = true;
    } else {
        let mut iter = words.iter().copied().peekable();
        while let Some(word) = iter.next() {
            if word.is_empty() {
                if !o.loose && iter.peek() == Some(&"=") {
                    return Err(InvalidRange);
                }
                continue;
            }
            let mut token = word.to_string();
            if word == "~" && iter.peek() == Some(&">") {
                iter.next();
                token.push('>');
            }
            if matches!(word, "~" | "~>" | "^" | "~=" | "^=") {
                while iter.peek() == Some(&"") {
                    iter.next();
                }
                if let Some(next) = iter.next() {
                    token.push_str(next);
                }
            }
            match expand(&token, o) {
                Ok(group) => {
                    valid = true;
                    list.extend(group);
                }
                Err(_) if o.loose => continue,
                Err(_) => return Err(Error::InvalidComparator(token)),
            }
        }
    }
    let mut out = Vec::new();
    for s in list {
        if s == if o.include_prerelease {
            ">=0.0.0-0"
        } else {
            ">=0.0.0"
        } {
            continue;
        }
        let c = Comparator::parse_with(&s, o)?;
        if c.operator == "<"
            && c.semver
                .as_ref()
                .is_some_and(|v| v.core() == [0, 0, 0] && v.prerelease == ["0"])
        {
            return Ok(vec![c]);
        }
        if !out.contains(&c) {
            out.push(c);
        }
    }
    if out.is_empty() && valid {
        out.push(Comparator::parse_with("", o)?);
    }
    Ok(out)
}

/// Inputs understood by the upstream Range constructor. Option-compatible
/// objects can be used directly, while differing options require reparsing.
#[derive(Debug, Clone, Copy)]
pub enum RangeInput<'a> {
    Raw(&'a str),
    Parsed(&'a Range),
    Comparator(&'a Comparator),
}

impl<'a> From<&'a str> for RangeInput<'a> {
    fn from(raw: &'a str) -> Self {
        Self::Raw(raw)
    }
}

impl<'a> From<&'a String> for RangeInput<'a> {
    fn from(raw: &'a String) -> Self {
        Self::Raw(raw)
    }
}

impl<'a> From<&'a Range> for RangeInput<'a> {
    fn from(range: &'a Range) -> Self {
        Self::Parsed(range)
    }
}

impl<'a> From<&'a Comparator> for RangeInput<'a> {
    fn from(comparator: &'a Comparator) -> Self {
        Self::Comparator(comparator)
    }
}

impl Range {
    pub fn from_input<'a>(
        input: impl Into<RangeInput<'a>>,
        options: Options,
    ) -> Result<std::borrow::Cow<'a, Self>, Error> {
        use std::borrow::Cow;
        match input.into() {
            RangeInput::Parsed(r) if r.options == options => Ok(Cow::Borrowed(r)),
            RangeInput::Parsed(r) => Self::parse_with(&r.raw, options).map(Cow::Owned),
            RangeInput::Raw(raw) => Self::parse_with(raw, options).map(Cow::Owned),
            RangeInput::Comparator(c) => Ok(Cow::Owned(Self {
                raw: c.to_string(),
                set: vec![Arc::from([c.clone()])],
                formatted: Default::default(),
                options,
            })),
        }
    }
}

use crate::internal::{constants::whitespace, lrucache::LruCache};
use crate::{
    Comparator,
    Error::{self, InvalidRange},
    Options, SemVer,
    classes::{comparator::split_operator, semver::number},
};
use std::{borrow::Cow, cell::RefCell, fmt, sync::Arc};
type Group = Arc<[Comparator]>;
type Cache = LruCache<(Options, Arc<str>), Group>;
thread_local! {
    static CACHE:RefCell<Cache>=RefCell::new(Cache::new());
}

fn parsed_group(raw: &str, options: Options) -> Result<Group, Error> {
    cached_group(raw, options, false)
}

fn cached_group(raw: &str, options: Options, direct: bool) -> Result<Group, Error> {
    // Range.parseRange strips builds before the cache lookup. Preserve the
    // original range.raw separately for reconstruction with other options.
    let stripped = strip_build_metadata(raw);
    let raw = stripped.as_ref();
    let parse = || {
        // The constructor trims and collapses whitespace before invoking
        // parseRange. A direct call retains it in the memo key. Convert
        // separators only for parsing and preserve empty edge comparators.
        if direct && raw.chars().any(|c| c != ' ' && whitespace(c)) {
            parse_range(&raw.replace(whitespace, " "), options)
        } else {
            parse_range(raw, options)
        }
    };
    // Do not retain unusually large untrusted inputs in worker-local caches.
    if raw.len() > 1024 {
        return parse().map(Arc::from);
    }
    CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        // Packument scans commonly test many versions against one spec.
        if let Some(group) = cache.recent_if(|(o, key)| *o == options && key.as_ref() == raw) {
            return Ok(group.clone());
        }
        let key = (options, Arc::from(raw));
        if let Some(group) = cache.get(&key) {
            return Ok(group.clone());
        }
        let group: Group = parse()?.into();
        // Range.parseRange returns an unsatisfiable comparator before
        // memoization. An empty list from loose filtering is still cached.
        if !group.first().is_some_and(null_set) {
            cache.set(key, Some(group.clone()));
        }
        Ok(group)
    })
}

// Preserve npm's ECMAScript trim + whitespace collapse. A normalized
// comparator or comparator list can borrow the input, even after trimming.
pub(super) fn normalize(input: &str) -> Cow<'_, str> {
    let s = input.trim_matches(whitespace);
    let mut space = false;
    for c in s.chars() {
        if whitespace(c) && (c != ' ' || space) {
            let mut raw = String::with_capacity(s.len());
            for part in s.split(whitespace).filter(|part| !part.is_empty()) {
                if !raw.is_empty() {
                    raw.push(' ');
                }
                raw.push_str(part);
            }
            return Cow::Owned(raw);
        }
        space = c == ' ';
    }
    Cow::Borrowed(s)
}

fn null_set(c: &Comparator) -> bool {
    c.operator == "<"
        && c.semver
            .as_ref()
            .is_some_and(|v| v.core() == [0, 0, 0] && v.prerelease == ["0"])
}

fn test_group(group: &[Comparator], v: &SemVer, options: Options) -> bool {
    group.iter().all(|c| c.test(v))
        && (options.include_prerelease
            || v.prerelease.is_empty()
            || group
                .iter()
                .filter_map(|c| c.semver.as_ref())
                .any(|target| !target.prerelease.is_empty() && target.core() == v.core()))
}

#[derive(Debug, Clone)]
pub struct Range {
    pub raw: String,
    pub set: Vec<Group>,
    pub options: Options,
    direct_comparator: bool,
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
        let raw = normalize(s).into_owned();
        // Parse every branch for errors, but keep only the first null
        // set as a fallback and stop collecting once ANY wins.
        let mut first_null = None;
        let mut any = false;
        for group in raw.split("||") {
            let group = parsed_group(group.trim_matches(whitespace), options)?;
            if any || group.is_empty() {
                continue;
            }
            if null_set(&group[0]) {
                first_null.get_or_insert(group);
                continue;
            }
            if group.len() == 1 && group[0].semver.is_none() {
                any = true;
                set = vec![group];
            } else {
                set.push(group);
            }
        }
        if set.is_empty() {
            let Some(group) = first_null else {
                return Err(Error::InvalidRangeInput(raw));
            };
            set.push(group);
        }
        Ok(Self {
            set,
            options,
            raw,
            direct_comparator: false,
            formatted: Default::default(),
        })
    }
    /// Check validRange's success without collecting the comparator
    /// groups or retaining the original spelling. A loose parse may
    /// discard a branch, but it must retain at least one group.
    pub fn is_valid_with(spec: &str, options: Options) -> bool {
        let mut valid = false;
        for raw in normalize(spec).split("||") {
            let Ok(group) = parsed_group(raw.trim_matches(whitespace), options) else {
                return false;
            };
            valid |= !group.is_empty();
        }
        valid
    }

    /// Parse one conjunction with this range's options, without splitting
    /// at "||" or discarding an empty list from loose comparator filtering.
    pub fn parse_range(&self, group: &str) -> Result<Arc<[Comparator]>, Error> {
        // Constructing from a Comparator returns before assigning options.
        // parseRange reads includePrerelease to build even a cached key.
        if self.direct_comparator {
            return Err(Error::MissingRangeOptions);
        }
        cached_group(group, self.options, true)
    }

    /// Parse a string with the range's options. An invalid version never
    /// matches, even when the range contains an ANY comparator.
    pub fn test_str(&self, raw: &str) -> bool {
        self.try_test_str(raw).unwrap_or(false)
    }

    /// Range.test catches errors parsing the candidate string, but
    /// comparison may still fail after the candidate has been parsed.
    pub fn try_test_str(&self, raw: &str) -> Result<bool, Error> {
        match SemVer::parse_with(raw, self.test_options()) {
            Ok(version) => self.try_test(&version),
            Err(_) => Ok(false),
        }
    }

    // The Comparator constructor branch returns before assigning loose.
    // Range.test parses strings strictly but accepts existing SemVer objects.
    pub(crate) fn test_options(&self) -> Options {
        Options {
            loose: self.options.loose && !self.direct_comparator,
            ..self.options
        }
    }

    pub fn test(&self, v: &SemVer) -> bool {
        self.try_test(v).unwrap_or(false)
    }

    pub(crate) fn recheck_bounds(raw: &str, options: Options) -> bool {
        options.loose && options.include_prerelease && raw.len() >= crate::MAX_LENGTH
    }

    fn test_bounds(&self, v: &SemVer) -> Result<bool, Error> {
        if self.direct_comparator || !Self::recheck_bounds(&self.raw, self.options) {
            return Ok(self.set.iter().any(|g| test_group(g, v, self.options)));
        }
        // Comparator.parse constructs each bound with only the loose flag.
        // cmp reconstructs it with includePrerelease, so an inserted hyphen
        // may push its normalized text over MAX_LENGTH. Check only bounds
        // actually reached by the short-circuiting range test.
        'groups: for group in &self.set {
            for comparator in group.iter() {
                if let Some(bound) = &comparator.semver
                    && !bound.prerelease.is_empty()
                {
                    let _ = SemVer::from_version(bound, self.options)?;
                }
                if !comparator.test(v) {
                    continue 'groups;
                }
            }
            return Ok(true);
        }
        Ok(false)
    }

    /// Preserve errors from npm's comparator conversion or from testing
    /// a matching prerelease against a directly supplied Comparator.
    pub fn try_test(&self, v: &SemVer) -> Result<bool, Error> {
        // An incremented SemVer may have a core above MAX_SAFE_INTEGER
        // or a prerelease longer than MAX_LENGTH. JS revalidates only
        // when a non-wildcard comparator changes the parsing options.
        let oversized = (self.direct_comparator || v.options != self.options)
            && v.core().into_iter().any(|n| n > crate::MAX_SAFE_INTEGER);
        let needs_check = !v.prerelease.is_empty() || oversized;
        if needs_check
            && let Some(first) = self.set.first().and_then(|group| group.first())
        {
            if self.direct_comparator {
                // new Range(comparator) returns before setting options.
                // cmp uses the comparator's own loose flag, even when
                // an incremented release has no prerelease identifiers.
                if let Some(bound) = &first.semver {
                    let version = SemVer::from_version(v, bound.options)?;
                    if !first.test(&version) {
                        return Ok(false);
                    }
                }
                // testSet reads includePrerelease only after a match.
                return if v.prerelease.is_empty() {
                    Ok(true)
                } else {
                    Err(Error::MissingRangeOptions)
                };
            }
            if v.options != self.options && first.semver.is_some() {
                let version = SemVer::from_version(v, self.options)?;
                return self.test_bounds(&version);
            }
        }
        self.test_bounds(v)
    }

    // The predicate only needs one result per group. Parse every branch:
    // a later invalid range can reject a match, and a wildcard supersedes
    // explicit prerelease comparisons regardless of its position.
    pub(crate) fn test_spec(spec: &str, v: &SemVer, options: Options) -> bool {
        let raw = normalize(spec);
        if !raw.contains("||") {
            return parsed_group(&raw, options)
                .is_ok_and(|group| !group.is_empty() && test_group(&group, v, options));
        }
        let mut wildcard = None;
        let mut matched = false;
        for part in raw.split("||") {
            let Ok(group) = parsed_group(part.trim_matches(whitespace), options) else {
                return false;
            };
            let Some(first) = group.first() else {
                continue;
            };
            if wildcard.is_none() {
                if first.semver.is_none() {
                    wildcard = Some(test_group(&group, v, options));
                } else if !matched && !null_set(first) {
                    matched = test_group(&group, v, options);
                }
            }
        }
        wildcard.unwrap_or(matched)
    }
    // Range.intersects forwards the method's options argument. Omitting
    // it does not inherit the flags used to parse the left-hand range.
    pub fn try_intersects(&self, other: Option<&Self>) -> Result<bool, Error> {
        self.try_intersects_with(other, Options::default())
    }
    pub fn try_intersects_with(
        &self,
        other: Option<&Self>,
        comparison: Options,
    ) -> Result<bool, Error> {
        self.intersect_sets(other.ok_or(Error::MissingRange)?, comparison)
    }
    pub fn intersects(&self, other: &Self) -> bool {
        self.intersects_with(other, Options::default())
    }

    /// Compare existing bounds with explicit intersection options. Unlike
    /// ranges::intersects_with, this does not expand wildcard ranges again.
    pub fn intersects_with(&self, other: &Self, comparison: Options) -> bool {
        self.intersect_sets(other, comparison).unwrap_or(false)
    }

    fn intersect_sets(&self, other: &Self, options: Options) -> Result<bool, Error> {
        let compatible = |left: &Comparator, right: &[Comparator]| -> Result<bool, Error> {
            for bound in right {
                if !left.try_intersects(Some(bound), options)? {
                    return Ok(false);
                }
            }
            Ok(true)
        };
        // isSatisfiable pops the last comparator first. Preserve that order
        // so a mismatch short-circuits before a later conversion error.
        let satisfiable = |group: &[Comparator]| -> Result<bool, Error> {
            for (i, bound) in group.iter().enumerate().rev() {
                if !compatible(bound, &group[..i])? {
                    return Ok(false);
                }
            }
            Ok(true)
        };
        for left in &self.set {
            if !satisfiable(left)? {
                continue;
            }
            'next: for right in &other.set {
                if !satisfiable(right)? {
                    continue;
                }
                for bound in left.iter() {
                    if !compatible(bound, right)? {
                        continue 'next;
                    }
                }
                return Ok(true);
            }
        }
        Ok(false)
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
                    _ => super::semver::patch_width(part, o.loose),
                };
                let (patch, suffix) = part.split_at(width);
                // XRANGEPLAIN accepts prerelease suffixes on wildcard patches.
                // Validate the suffix even though expansion drops it.
                if !suffix.is_empty() {
                    super::semver::check_range_suffix(suffix, o.loose)?;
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
                // These captures are never converted to SemVer components.
                // Only enforce XRANGEIDENTIFIER's syntax and regex limits.
                let max = crate::MAX_LENGTH + usize::from(!o.loose);
                if part.is_empty()
                    || part.len() > max
                    || !part.bytes().all(|b| b.is_ascii_digit())
                    || (!o.loose && part.len() > 1 && part.starts_with('0'))
                {
                    return Err(InvalidRange);
                }
                continue;
            }
            if idx != precision || idx >= 2 || (o.loose && part.len() > crate::MAX_LENGTH) {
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
    // Only the incremented field passes through unary + in range.js.
    // Keep preceding digits until SemVer checks the expanded bound's length.
    fn next(&self, raw: &str, precision: usize) -> String {
        let [a, b, c] = self.version.core();
        if precision == 1 {
            return format!("{}.0.0", a + 1);
        }
        let mut fields = raw.trim_start_matches(['v', '=', ' ']).split('.');
        let major = fields.next().unwrap();
        if precision == 2 {
            format!("{major}.{}.0", b + 1)
        } else {
            let minor = fields.next().unwrap();
            format!("{major}.{minor}.{}", c + 1)
        }
    }
    fn partial_bound(&self, raw: &str, op: &str, suffix: &str) -> String {
        // replaceGTE0 compares the expanded spelling before Comparator
        // normalizes leading zeros in loose mode. Keep captured digits.
        let mut fields = raw.trim_start_matches(['v', '=', ' ']).split('.');
        let major = fields.next().unwrap();
        if self.precision == 1 {
            format!("{op}{major}.0.0{suffix}")
        } else {
            let minor = fields.next().unwrap();
            format!("{op}{major}.{minor}.0{suffix}")
        }
    }
    fn lower(&self, raw: &str, o: Options) -> String {
        let z = if o.include_prerelease { "-0" } else { "" };
        self.partial_bound(raw, ">=", z)
    }
}
// replaceCaret, replaceTilde and upper hyphen bounds insert a separator
// before loose prereleases. Keep the original digits for the length check.
fn prerelease_bound(op: &str, raw: &str, o: Options) -> Result<String, Error> {
    let raw = raw.trim_start_matches(['v', '=', ' ']);
    let mut fields = raw.splitn(3, '.');
    let major = fields.next().ok_or(InvalidRange)?;
    let minor = fields.next().ok_or(InvalidRange)?;
    let tail = fields.next().ok_or(InvalidRange)?;
    let (patch, pre) = super::semver::split_patch(tail, o.loose)?;
    let pre = pre.ok_or(InvalidRange)?;
    Ok(format!("{op}{major}.{minor}.{patch}-{pre}"))
}

fn hyphen_replace(a: &str, b: &str, o: Options) -> Result<Vec<String>, Error> {
    // hyphenReplace retains full endpoints verbatim, but reconstructs partial
    // bounds and upper prereleases from the captured numeric components.
    let lo = Partial::parse(a.trim_start_matches(['v', '=', ' ']), o, false)?;
    let hi = Partial::parse(b.trim_start_matches(['v', '=', ' ']), o, false)?;
    let mut out = vec![];
    if lo.precision == 3 {
        let suffix = if o.include_prerelease && lo.version.prerelease.is_empty() {
            "-0"
        } else {
            ""
        };
        out.push(format!(">={a}{suffix}"));
    } else if lo.precision > 0 {
        out.push(lo.lower(a, o));
    }
    if hi.precision > 0 {
        if hi.precision < 3 || (o.include_prerelease && hi.version.prerelease.is_empty()) {
            out.push(format!("<{}-0", hi.next(b, hi.precision)));
        } else if hi.version.prerelease.is_empty() {
            out.push(format!("<={b}"));
        } else {
            out.push(prerelease_bound("<=", b, o)?);
        }
    }
    Ok(out)
}
fn split_range_token(token: &str) -> (&'static str, &str) {
    if let Some(rest) = token.strip_prefix('^') {
        ("^", rest)
    } else if let Some(rest) = token.strip_prefix('~') {
        ("~", rest.strip_prefix('>').unwrap_or(rest))
    } else {
        split_operator(token)
    }
}

// Loose parsing drops tokens that fail the comparator grammar. A valid
// token exceeding MAX_LENGTH or MAX_SAFE_INTEGER fails in the constructor.
// Recheck only rejected long tokens, substituting safe numbers to distinguish
// syntax errors from overflow without duplicating the wildcard grammar.
fn loose_bound_overflows(token: &str, options: Options) -> bool {
    if token.len() < crate::MAX_SAFE_COMPONENT_LENGTH {
        return false;
    }
    let (_, raw) = split_range_token(token);
    let mut rest = raw.trim_start_matches(['v', '=']);
    let mut checked = String::new();
    let mut start = 0;
    for index in 0..3 {
        if index == 2 && raw.len() > crate::MAX_LENGTH {
            // Both core fields already match the loose regex. A valid
            // patch and suffix complete a comparator whose constructor
            // will reject its total length, even beside a valid range.
            let patch = super::semver::patch_width(rest, true);
            if patch > 0 {
                return patch == rest.len()
                    || super::semver::check_range_suffix(&rest[patch..], true).is_ok();
            }
        }
        let width = rest.bytes().take_while(u8::is_ascii_digit).count();
        if width == 0 || width > crate::MAX_LENGTH {
            break;
        }
        if width >= crate::MAX_SAFE_COMPONENT_LENGTH && number(&rest[..width], true).is_err() {
            let offset = token.len() - rest.len();
            checked.push_str(&token[start..offset]);
            checked.push('1');
            start = offset + width;
        }
        let Some(next) = rest[width..].strip_prefix('.') else {
            break;
        };
        rest = next;
    }
    if start == 0 {
        return false;
    }
    checked.push_str(&token[start..]);
    expand(&checked, options).is_ok()
}

fn expand(token: &str, o: Options) -> Result<Vec<String>, Error> {
    let (op, s) = split_range_token(token);
    let s = if matches!(op, "^" | "~") {
        s.trim_start_matches(['v', '='])
    } else {
        s
    };
    let p = match Partial::parse(s, o, !matches!(op, "^" | "~")) {
        Ok(p) => p,
        Err(error) => {
            // replaceStars runs once after caret, tilde and X-range expansion.
            // The remainder must already be a comparator, not another range.
            let Some((before, after)) = token.split_once('*') else {
                return Err(error);
            };
            let before = before.strip_suffix('=').unwrap_or(before);
            let before = before.strip_suffix(['<', '>']).unwrap_or(before);
            let value = format!("{before}{after}");
            Comparator::parse_with(&value, o)?;
            return Ok(vec![value]);
        }
    };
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
                // replaceCaret compares the captured strings to '0' before
                // loose parsing normalizes leading zeros in the bounds.
                let mut fields = s.split('.');
                if fields.next() != Some("0") {
                    1
                } else if fields.next() != Some("0") {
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
            p.lower(s, o)
        } else if o.loose && !v.prerelease.is_empty() {
            prerelease_bound(">=", s, o)?
        } else {
            format!(">={s}")
        };
        return Ok(vec![lo, format!("<{}-0", p.next(s, idx))]);
    }
    if p.precision == 3 {
        // The >=0.0.0 wildcard check precedes comparator normalization.
        return Ok(vec![token.to_owned()]);
    }
    let z = if o.include_prerelease { "-0" } else { "" };
    Ok(vec![match op {
        ">" => format!(">={}{z}", p.next(s, p.precision)),
        "<=" => format!("<{}-0", p.next(s, p.precision)),
        "<" => p.partial_bound(s, "<", "-0"),
        _ => p.lower(s, o),
    }])
}
// node-semver classes/range.js removes every BUILD match, even adjacent ones.
// Leave unmatched punctuation for the usual strict or loose range parser.
fn strip_build_metadata(s: &str) -> Cow<'_, str> {
    let Some((first, rest)) = s.split_once('+') else {
        return Cow::Borrowed(s);
    };
    if !rest.is_empty() && crate::internal::identifiers::identifier_len(rest, false) == rest.len() {
        return Cow::Borrowed(first);
    }
    let mut stripped = String::with_capacity(s.len());
    stripped.push_str(first);
    for part in rest.split('+') {
        let consumed = crate::internal::identifiers::identifier_len(part, false);
        if consumed == 0 {
            stripped.push('+');
        }
        stripped.push_str(&part[consumed..]);
    }
    Cow::Owned(stripped)
}

fn parse_range(s: &str, o: Options) -> Result<Vec<Comparator>, Error> {
    let mut stripped = Cow::Borrowed(s);
    let mut list = vec![];
    let mut valid = false;
    // Hyphen matching precedes comparator whitespace removal. Partial
    // endpoints discard their prefixes, but complete bounds may retain
    // spaces that must pass through the ordinary comparator parser.
    if let Some((from, to)) = stripped.trim_matches(' ').split_once(" - ")
        // HYPHENRANGE allows only one space after either endpoint.
        // Removing builds can expose extra spaces after normalization.
        && !from.ends_with(' ')
        && !s.ends_with("  ")
        && let Ok(bounds) = hyphen_replace(from, to, o)
    {
        if bounds.iter().any(|bound| bound.contains(' ')) {
            stripped = Cow::Owned(bounds.join(" "));
        } else {
            list = bounds;
            valid = true;
        }
    }
    if !valid {
        let normalized = crate::trim_comparator_whitespace(&stripped);
        crate::debug(format_args!("comparator trim {normalized}"));
        // A group containing only stripped builds can leave spaces
        // between empty comparators. It still denotes the wildcard.
        let blank = normalized.trim_start_matches(' ').is_empty();
        valid = blank || (o.loose && normalized.starts_with(' '));
        let mut iter = normalized.split(' ').peekable();
        while let Some(word) = iter.next() {
            if word.is_empty() {
                // Stripping a build can expose spaces after trim(). The
                // final split(/\s+/) keeps empty edge comparators, but
                // collapses interior runs. A trailing tilde or caret may
                // already have consumed the last space below.
                valid |= o.loose && iter.peek().is_none();
                if !o.loose && iter.peek() == Some(&"=") {
                    return Err(InvalidRange);
                }
                continue;
            }
            let mut token = Cow::Borrowed(word);
            // TILDETRIM and CARETTRIM run globally before splitting.
            // Inspect the last original word rather than the joined token:
            // "~ > bad" has only one matching gap, while "~ ^ 2" has two.
            let mut last = word;
            while last.ends_with(['~', '^']) || last.ends_with("~>") {
                // Each trim consumes exactly one remaining space. An
                // empty word left by BUILDSTRIPRE ends this token.
                let Some(next) = iter.next() else { break };
                if last.ends_with("~>") {
                    token.to_mut().pop();
                }
                token.to_mut().push_str(next);
                last = next;
            }
            match expand(&token, o) {
                Ok(group) => {
                    valid = true;
                    list.extend(group);
                }
                Err(_) if o.loose && !loose_bound_overflows(&token, o) => continue,
                Err(_) => return Err(Error::InvalidComparator(token.into_owned())),
            }
        }
    }
    let mut out: Vec<Comparator> = Vec::new();
    let mut null = None;
    // Short conjunctions need no extra allocations. Index long lists by
    // normalized comparator text to avoid scanning all preceding bounds.
    let mut seen = (list.len() > 16).then(std::collections::HashSet::new);
    for s in list {
        if s == if o.include_prerelease {
            ">=0.0.0-0"
        } else {
            ">=0.0.0"
        } {
            continue;
        }
        let c = Comparator::parse_with(&s, o)?;
        // Range.parseRange constructs every comparator before it collapses
        // an empty set. A later generated bound can still fail validation.
        if null.is_some() {
            continue;
        }
        if null_set(&c) {
            null = Some(c);
            continue;
        }
        let fresh = match &mut seen {
            Some(keys) => keys.insert(c.to_string()),
            None => !out
                .iter()
                .any(|prev| prev.operator == c.operator && prev.same_version(&c)),
        };
        if fresh {
            out.push(c);
        }
    }
    if let Some(c) = null {
        return Ok(vec![c]);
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
        match input.into() {
            RangeInput::Parsed(r) if !r.direct_comparator && r.options == options => {
                Ok(Cow::Borrowed(r))
            }
            RangeInput::Parsed(r) => Self::parse_with(&r.raw, options).map(Cow::Owned),
            RangeInput::Raw(raw) => Self::parse_with(raw, options).map(Cow::Owned),
            RangeInput::Comparator(c) => Ok(Cow::Owned(Self {
                raw: c.to_string(),
                direct_comparator: true,
                set: vec![Arc::from([c.clone()])],
                formatted: Default::default(),
                options,
            })),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // npm/node-semver 10745038 test/classes/range.js "ranges intersect".
    // ranges/intersects.js forwards its options after construction.
    #[test]
    fn intersection_method_options_default_independently_of_constructor_flags() {
        let opts = Options {
            loose: false,
            include_prerelease: true,
        };
        let left = Range::parse_with("1.2.3-beta", opts).unwrap();
        for raw in [">=1.0.0", "*"] {
            let right = Range::parse_with(raw, opts).unwrap();
            assert!(!left.intersects(&right));
            assert_eq!(left.try_intersects(Some(&right)), Ok(false));
            assert!(left.intersects_with(&right, opts));
            assert_eq!(crate::intersects_with(&left, &right, opts), Ok(true));
        }
    }

    // npm/node-semver 10745038 test/ranges/intersects.js "ranges intersect".
    // Direct Comparator inputs retain their original loose parsing mode.
    #[test]
    fn direct_comparator_intersections_preserve_conversion_errors() {
        let loose = Options {
            loose: true,
            ..Options::default()
        };
        let exact = Comparator::parse_with("1.2.3-09007199254740991", loose).unwrap();
        let lower = ">=1.2.3-0";
        assert_eq!(crate::intersects(&exact, lower), Ok(false));
        assert_eq!(crate::intersects(lower, &exact), Err(Error::InvalidVersion));
        assert_eq!(
            crate::intersects(&exact, &exact),
            Err(Error::InvalidComparator(exact.to_string()))
        );
        assert_eq!(crate::intersects("*", &exact), Ok(true));
        assert_eq!(crate::intersects_with(lower, &exact, loose), Ok(true));
    }

    // npm/node-semver 10745038 test/classes/range.js "convert comparator
    // to range" and "range as argument to range ctor".
    #[test]
    fn direct_comparator_ranges_parse_strings_strictly_until_rebuilt() {
        let loose = Options {
            loose: true,
            ..Options::default()
        };
        let cmp = Comparator::parse_with(">=1.2.3", loose).unwrap();
        let direct = Range::from_input(&cmp, loose).unwrap();
        let version = SemVer::parse_with("01.02.03", loose).unwrap();
        assert!(!direct.test_str("01.02.03"));
        assert!(direct.test(&version));
        assert!(!crate::satisfies_input("01.02.03", &cmp, loose));
        assert!(crate::satisfies_input(&version, &cmp, loose));
        let rebuilt = Range::from_input(direct.as_ref(), loose).unwrap();
        assert!(rebuilt.test_str("01.02.03"));
        // classes/range.js parseRange checks options before consulting
        // the cache. The reconstructed instance has its own options.
        for group in ["", "*", "1.2.3", "1.2.3+build"] {
            assert!(rebuilt.parse_range(group).is_ok());
            let error = direct.parse_range(group).unwrap_err();
            assert_eq!(error, Error::MissingRangeOptions);
        }
        let zero = Comparator::parse_with(">=0.0.0", loose).unwrap();
        let direct = Range::from_input(&zero, loose).unwrap();
        assert_eq!(direct.format(), ">=0.0.0");
        let rebuilt = Range::from_input(direct.as_ref(), loose).unwrap();
        assert_eq!(rebuilt.format(), "");
    }

    // npm/node-semver 10745038 classes/range.js constructor and testSet:
    // a direct Comparator lacks options until rebuilt from its raw text.
    #[test]
    fn direct_prerelease_checks_reach_options_only_after_comparison() {
        let candidate = SemVer::parse("2.0.0-rc").unwrap();
        for loose in [false, true] {
            let options = Options {
                loose,
                include_prerelease: true,
            };
            let cmp = Comparator::parse_with(">=1.0.0", options).unwrap();
            let direct = Range::from_input(&cmp, options).unwrap();
            let low = SemVer::parse("1.0.0-rc").unwrap();
            assert_eq!(direct.try_test(&low), Ok(false));
            assert_eq!(direct.try_test(&candidate), Err(Error::MissingRangeOptions));
            assert!(!direct.test(&candidate));
            assert!(direct.test_str("2.0.0"));
            assert_eq!(direct.try_test_str("not-a-version"), Ok(false));
            assert_eq!(direct.try_test_str("02.0.0-rc"), Ok(false));
            assert_eq!(direct.try_test_str("1.0.0-rc"), Ok(false));
            let matched = direct.try_test_str("2.0.0-rc");
            assert_eq!(matched, Err(Error::MissingRangeOptions));
            let rebuilt = Range::from_input(direct.as_ref(), options).unwrap();
            assert_eq!(rebuilt.try_test(&candidate), Ok(true));
            let versions = ["2.0.0-rc"];
            assert_eq!(
                crate::try_max_satisfying_input(&versions, &cmp, options),
                Err(Error::MissingRangeOptions)
            );
            assert_eq!(
                crate::simplify_with(&versions, &cmp, options),
                Err(Error::MissingRangeOptions)
            );
        }
    }

    // npm/node-semver 10745038 test/functions/satisfies.js and
    // classes/comparator.js test(), with a loose bound at MAX_LENGTH.
    #[test]
    fn normalized_loose_bounds_are_rechecked_in_evaluation_order() {
        let raw = format!("1.2.3{}bbb", "a.".repeat(124));
        assert_eq!(raw.len(), crate::MAX_LENGTH);
        let options = Options {
            loose: true,
            include_prerelease: true,
        };
        let invalid = Err(Error::InvalidVersion);
        for (spec, expected) in [
            (format!(">={raw}"), invalid.clone()),
            (format!(">3.0.0 >={raw}"), Ok(false)),
            (format!(">={raw} >3.0.0"), invalid.clone()),
            (format!("2.0.0 || >={raw}"), Ok(true)),
            (format!(">={raw} || *"), Ok(true)),
            (format!(">={raw} || 2.0.0"), invalid),
        ] {
            let range = Range::parse_with(&spec, options).unwrap();
            let candidate = SemVer::parse("2.0.0").unwrap();
            assert_eq!(range.try_test(&candidate), expected);
            let checked = crate::try_satisfies_input("2.0.0", &spec, options);
            assert_eq!(checked, expected);
            assert_eq!(range.test_str("2.0.0"), expected.unwrap_or(false));
        }
        let loose = Options {
            include_prerelease: false,
            ..options
        };
        let spec = format!(">={raw}");
        assert!(crate::satisfies_with("2.0.0", &spec, loose));
    }

    // npm/node-semver 10745038 classes/semver.js inc() and
    // classes/comparator.js test() with different constructor options.
    #[test]
    fn changed_options_revalidate_incremented_versions_except_for_any() {
        let mut high = crate::RawSemVer::parse("9007199254740991.0.0").unwrap();
        high.inc("major", "", Some(false)).unwrap();
        let mut long = crate::RawSemVer::parse("1.2.3").unwrap();
        let id = format!("{}bbb", "a.".repeat(124));
        long.inc("prerelease", &id, Some(false)).unwrap();
        let strict = Options::default();
        let pre = Options {
            include_prerelease: true,
            ..strict
        };
        let any = Range::parse_with("*", pre).unwrap();
        let checked = Range::parse_with(">=1.0.0", pre).unwrap();
        for version in [&high, &long] {
            assert_eq!(any.try_test(version.parsed()), Ok(true));
            let tested = checked.try_test(version.parsed());
            assert_eq!(tested, Err(Error::InvalidVersion));
            let result = crate::try_satisfies_input(version, ">=1.0.0", pre);
            assert_eq!(result, Err(Error::InvalidVersion));
        }
        let same = Range::parse(">=1.0.0").unwrap();
        assert_eq!(same.try_test(high.parsed()), Ok(true));
        let loose = Options {
            loose: true,
            ..strict
        };
        for (flags, expected) in [(loose, Err(Error::InvalidVersion)), (strict, Ok(true))] {
            let cmp = Comparator::parse_with(">=1.0.0", flags).unwrap();
            let direct = Range::from_input(&cmp, strict).unwrap();
            assert_eq!(direct.try_test(high.parsed()), expected);
            let any = Comparator::parse_with("", flags).unwrap();
            let wildcard = Range::from_input(&any, strict).unwrap();
            assert_eq!(wildcard.try_test(high.parsed()), Ok(true));
        }
        assert_eq!(same.try_test(long.parsed()), Ok(false));
    }

    // npm/node-semver 10745038 classes/range.js keeps one all-null
    // comparator set or one ANY, after parsing every branch.
    #[test]
    fn long_disjunctions_keep_the_first_null_or_wildcard_and_check_late_errors() {
        let nulls = "<* || ".repeat(100);
        let all_null = Range::parse(&format!("{nulls}>*")).unwrap();
        assert_eq!(all_null.set.len(), 1);
        assert_eq!(all_null.format(), "<0.0.0-0");
        let raw = format!("1 || * || {nulls}2");
        let any = Range::parse(&raw).unwrap();
        assert_eq!(any.set.len(), 1);
        assert_eq!(any.format(), "");
        let err = Range::parse(&format!("{raw} || bad")).unwrap_err();
        assert_eq!(err, Error::InvalidComparator("bad".into()));
        let other = Range::parse(&format!("1 || {nulls}2")).unwrap();
        assert_eq!(other.format(), ">=1.0.0 <2.0.0-0||>=2.0.0 <3.0.0-0");
    }

    // npm/node-semver@10745038 ranges/valid.js, classes/range.js:
    // check every disjunction before applying wildcard simplification.
    #[test]
    fn range_validation_agrees_with_strict_and_loose_construction() {
        for (raw, strict, loose) in [
            ("* || bad", false, true),
            ("bad || *", false, true),
            ("bad || bad", false, false),
            ("1 || bad", false, true),
            ("1 || 2", true, true),
            ("!=3", false, false),
            ("", true, true),
        ] {
            for (loose, expected) in [(false, strict), (true, loose)] {
                let opts = Options {
                    loose,
                    ..Options::default()
                };
                assert_eq!(Range::is_valid_with(raw, opts), expected, "{raw}");
                assert_eq!(Range::parse_with(raw, opts).is_ok(), expected, "{raw}");
            }
        }
    }

    // npm/node-semver 10745038 classes/range.js applies TILDETRIM
    // after trimComparatorWhitespace, before loose token filtering.
    #[test]
    fn separated_tilde_and_greater_than_consume_only_one_remaining_gap() {
        for (raw, token) in [("~> bad", "~bad"), ("~ > bad", "~>"), ("~>bad", "~>bad")] {
            let err = Range::parse(raw).unwrap_err();
            assert_eq!(err, Error::InvalidComparator(token.into()));
        }
        for raw in ["~ > 1.2.3", "~> 1.2.3", "~ +a 1.2.3"] {
            let range = Range::parse(raw).unwrap();
            assert_eq!(range.format(), ">=1.2.3 <1.3.0-0");
        }
        let loose = Options {
            loose: true,
            ..Options::default()
        };
        let range = Range::parse_with("~ > ^1.2.3", loose).unwrap();
        assert_eq!(range.format(), ">=1.2.3 <2.0.0-0");
        assert!(Range::parse_with("~> ^1.2.3", loose).is_err());
    }

    // npm/node-semver 10745038 internal/trim-comparator-whitespace.js
    // and internal/re.js TILDETRIM / CARETTRIM before loose filtering.
    #[test]
    fn equals_suffix_only_joins_a_following_version() {
        let loose = Options {
            loose: true,
            ..Options::default()
        };
        for (raw, token) in [("~= ^2", "~="), ("^= ~2", "^=")] {
            let err = Range::parse(raw).unwrap_err();
            assert_eq!(err, Error::InvalidComparator(token.into()));
            let range = Range::parse_with(raw, loose).unwrap();
            assert_eq!(range.format(), ">=2.0.0 <3.0.0-0");
        }
        for raw in ["~= 1", "^= 1", "~ = 1", "^ = 1"] {
            let range = Range::parse(raw).unwrap();
            assert_eq!(range.format(), ">=1.0.0 <2.0.0-0");
        }
    }

    // npm/node-semver 10745038 classes/range.js parseRange applies
    // global operator trims before discarding malformed loose tokens.
    #[test]
    fn repeated_operator_trims_do_not_leak_a_version_into_a_loose_range() {
        let loose = Options {
            loose: true,
            ..Options::default()
        };
        for (raw, token) in [
            ("~ ^ 2", "~^2"),
            ("^ ~ 2", "^~2"),
            ("^ ^ 2", "^^2"),
            ("~ ~ 2", "~~2"),
            ("abc^ 1.2.3", "abc^1.2.3"),
        ] {
            let err = Range::parse(raw).unwrap_err();
            assert_eq!(err, Error::InvalidComparator(token.into()));
            assert!(Range::parse_with(raw, loose).is_err());
        }
        let range = Range::parse_with("~ ^ 1.2.3 || 4", loose).unwrap();
        assert_eq!(range.format(), ">=4.0.0 <5.0.0-0");
    }

    #[test]
    fn residual_stars_are_removed_once_after_expansion() {
        // npm/node-semver@10745038 classes/range.js replaceStars and
        // test/fixtures/range-parse.js "* >=1.2.3 *", extended to adjacent stars.
        for loose in [false, true] {
            let options = Options {
                loose,
                ..Options::default()
            };
            for (raw, expected) in [
                ("* >=1.2.3 *", ">=1.2.3"),
                ("*>=1.2.3", ">=1.2.3"),
                ("1.2.3*", "1.2.3"),
                ("1.2.3>=*", "1.2.3"),
                ("1.2.3-rc*", "1.2.3-rc"),
                (">=1.2.3* <2", ">=1.2.3 <2.0.0-0"),
                ("<*", "<0.0.0-0"),
                ("1.2.*", ">=1.2.0 <1.3.0-0"),
            ] {
                let parsed = Range::parse_with(raw, options).unwrap();
                assert_eq!(parsed.format(), expected, "{raw}");
            }
            for raw in ["1.2.3**", "1.2.3-rc.*", "~1.2.3*", "1.*.5"] {
                assert!(Range::parse_with(raw, options).is_err(), "{raw}");
            }
        }
    }

    #[test]
    fn string_tests_use_the_ranges_own_options() {
        // npm/node-semver@10745038 test/classes/range.js "range tests" and
        // "negative range tests", test/fixtures/range-{include,exclude}.js.
        let any = Range::parse("*").unwrap();
        for raw in ["", "not a version", "v1.2.3-foo", "01.2.3"] {
            assert!(!any.test_str(raw));
        }
        let loose = Options {
            loose: true,
            ..Options::default()
        };
        let range = Range::parse_with("~ 1.0.3alpha", loose).unwrap();
        assert!(range.test_str("1.0.12"));
        assert!(range.test_str("01.0.3beta"));
        assert!(!range.test_str("1.1.0beta"));

        let pre = Options {
            include_prerelease: true,
            ..Options::default()
        };
        for (spec, lower, upper) in [
            ("2.x", "2.0.0-pre.0", "3.0.0-pre.0"),
            ("1.1.x", "1.1.0-a", "1.2.0-a"),
            ("~1.1", "1.1.0-a", "1.2.0-a"),
            ("^1.0.0", "1.0.1-rc1", "2.0.0-rc1"),
        ] {
            let range = Range::parse_with(spec, pre).unwrap();
            assert!(range.test_str(lower), "{spec}");
            assert!(!range.test_str(upper), "{spec}");
            assert!(!Range::parse(spec).unwrap().test_str(lower), "{spec}");
        }
    }

    // npm/node-semver 10745038 classes/range.js parseRange removes
    // builds before filtering loose comparators, after trimming each arm.
    #[test]
    fn loose_build_only_tokens_leave_wildcards_only_at_the_edges() {
        let options = Options {
            loose: true,
            include_prerelease: false,
        };
        for raw in ["bad +build", "+build bad", "bad +build || ^2"] {
            let range = Range::parse_with(raw, options).unwrap();
            assert_eq!(range.format(), "", "{raw}");
            assert!(range.test_str("1.2.3"));
            assert!(Range::parse(raw).is_err(), "{raw}");
        }
        for (raw, expected) in [
            ("~ +a >1.2.3", ">1.2.3"),
            ("^ +a +b 1.2.3", "1.2.3"),
            ("~> +a ^1.2.3", ">=1.2.3 <2.0.0-0"),
            ("^ +a +b", ""),
            ("~> +a +b", ""),
        ] {
            assert!(Range::parse(raw).is_err(), "{raw}");
            let range = Range::parse_with(raw, options).unwrap();
            assert_eq!(range.format(), expected, "{raw}");
        }
        for raw in ["bad +build worse", "^ +build", "~> +build"] {
            assert!(Range::parse_with(raw, options).is_err(), "{raw}");
        }
    }

    #[test]
    fn range_build_metadata_is_removed_globally() {
        // npm/node-semver@10745038 test/fixtures/range-parse.js, extended to adjacent builds.
        for (spec, expected) in [
            ("1.2.3+build - 2.0.0+build", ">=1.2.3 <=2.0.0"),
            ("1.2.3+build+local", "1.2.3"),
            ("~1.2+foo.1+bar", ">=1.2.0 <1.3.0-0"),
            ("1.2.3+one+two - 2+three+four", ">=1.2.3 <3.0.0-0"),
            ("^1.2.3-beta+build.1+foo.2", ">=1.2.3-beta <2.0.0-0"),
            ("1.2.3+one+two || 2.0.0+meta", "1.2.3||2.0.0"),
        ] {
            assert_eq!(Range::parse(spec).unwrap().format(), expected, "{spec}");
        }
        for spec in [
            "1.2.3+build..1",
            "1.2.3++foo",
            "1.2.3+foo?bar",
            "1.2.3+abc+β",
        ] {
            assert!(Range::parse(spec).is_err(), "{spec}");
        }
        assert!(SemVer::parse_with("1.2.3+build+local", Options::default()).is_err());
    }

    // npm/node-semver 10745038 classes/range.js replaceXRange and
    // hyphenReplace, extending test/fixtures/range-parse.js at MAX_LENGTH.
    #[test]
    fn expanded_comparators_keep_unincremented_digits_until_length_validation() {
        let options = Options {
            loose: true,
            include_prerelease: true,
        };
        for width in [250, 251] {
            let a = "0".repeat(width);
            for spec in [
                format!("<{a}.x"),
                format!(">{a}.1.x"),
                format!("<={a}.2"),
                format!("1 - {a}.2"),
                format!("1 - {a}.2.3"),
            ] {
                let parsed = Range::parse_with(&spec, options);
                assert_eq!(parsed.is_ok(), width == 250, "{spec}");
            }
        }
        for width in [256, 257] {
            let a = "0".repeat(width);
            for spec in [format!(">{a}.x"), format!(">1.{a}.x")] {
                let parsed = Range::parse_with(&spec, options);
                assert_eq!(parsed.is_ok(), width == 256, "{spec}");
            }
        }
    }

    // npm/node-semver@10745038 classes/range.js replaceGTE0, extending
    // test/fixtures/range-parse.js across loose zero-prefixed bounds.
    #[test]
    fn expanded_bounds_keep_leading_zeros_until_wildcard_removal() {
        for include_prerelease in [false, true] {
            let options = Options {
                loose: true,
                include_prerelease,
            };
            let z = if include_prerelease { "-0" } else { "" };
            for (spec, upper) in [
                ("00.*", "1.0.0"),
                ("^00", "1.0.0"),
                ("~v0.00", "0.1.0"),
                ("0.00 - 1", "2.0.0"),
            ] {
                let range = Range::parse_with(spec, options).unwrap();
                let expected = format!(">=0.0.0{z} <{upper}-0");
                assert_eq!(range.format(), expected, "{spec}");
            }
            let parse = |spec| Range::parse_with(spec, options).unwrap().to_string();
            assert_eq!(parse(">=00"), format!(">=0.0.0{z}"));
            assert_eq!(parse("0.x"), "<1.0.0-0");
            assert_eq!(parse("^0.0.0-00"), ">=0.0.0-0 <0.0.1-0");
        }
    }

    // npm/node-semver 10745038 classes/range.js replaceCaret, replaceTilde
    // and hyphenReplace discard numeric fields after the first wildcard.
    #[test]
    fn discarded_fields_need_valid_syntax_but_can_exceed_max_safe_integer() {
        for loose in [false, true] {
            let options = Options {
                loose,
                ..Default::default()
            };
            for (raw, expected) in [
                ("~1.x.9007199254740992", ">=1.0.0 <2.0.0-0"),
                ("^*.9007199254740992", ""),
                ("1.x.9007199254740992 - 2.0.0", ">=1.0.0 <=2.0.0"),
                ("1.2.3 - 2.x.9007199254740992", ">=1.2.3 <3.0.0-0"),
            ] {
                let range = Range::parse_with(raw, options).unwrap();
                assert_eq!(range.format(), expected, "{raw}");
            }
            let limit = if loose { 512 } else { 257 };
            let raw = format!("~1.x.{}", "9".repeat(limit));
            assert!(Range::parse_with(&raw, options).is_ok());
            assert!(Range::parse_with(&format!("{raw}9"), options).is_err());
        }
        for invalid in ["1.x.9007199254740992", "^1.x.07", "^1.x.", "~x.xyz"] {
            assert!(Range::parse(invalid).is_err(), "{invalid}");
        }
    }

    // npm/node-semver 10745038 classes/range.js replaceXRange,
    // replaceTilde and replaceCaret discard valid wildcard suffixes.
    #[test]
    fn wildcard_suffixes_limit_each_identifier_before_discarding() {
        let letters = "a".repeat(251);
        let digits = "9".repeat(257);
        for loose in [false, true] {
            let options = Options {
                loose,
                ..Default::default()
            };
            let parse = |raw: &str| Range::parse_with(raw, options);
            for (prefix, expected) in [
                ("1.2.x", ">=1.2.0 <1.3.0-0"),
                ("~1.2.x", ">=1.2.0 <1.3.0-0"),
                ("^1.x.0", ">=1.0.0 <2.0.0-0"),
            ] {
                let range = parse(&format!("{prefix}-{letters}.rc.2")).unwrap();
                assert_eq!(range.format(), expected);
                assert!(parse(&format!("{prefix}-{letters}a")).is_err());
                assert_eq!(parse(&format!("{prefix}-{digits}")).is_ok(), !loose);
                assert_eq!(parse(&format!("{prefix}{letters}")).is_ok(), loose);
            }
            assert!(parse(&format!("1.2.3-{letters}")).is_err());
            assert!(parse(&format!("^1.2.3-{letters}")).is_err());
        }
    }

    // npm/node-semver 10745038 internal/re.js XRANGEPLAINLOOSE allows
    // a final patch digit to start the discarded prerelease after an X.
    #[test]
    fn discarded_loose_patches_can_start_a_dotted_prerelease() {
        let options = Options {
            loose: true,
            ..Default::default()
        };
        for raw in ["~1.x.34.beta", "^1.x.34.5", "~1.x.99.rc.2"] {
            assert!(Range::parse(raw).is_err());
            let parsed = Range::parse_with(raw, options).unwrap();
            assert_eq!(parsed.format(), ">=1.0.0 <2.0.0-0");
        }
        for raw in ["~1.x.3.beta", "^1.x.34..5", "~1.x.99."] {
            assert!(Range::parse_with(raw, options).is_err());
        }
        for suffix in ["a", "-a", ".a"] {
            let raw = format!("~1.x.{}{suffix}", "9".repeat(512));
            assert!(Range::parse_with(&raw, options).is_ok());
            let raw = format!("~1.x.{}{suffix}", "9".repeat(513));
            assert!(Range::parse_with(&raw, options).is_err());
        }
    }

    #[test]
    fn expanded_loose_prereleases_count_inserted_separator_before_normalization() {
        // npm/node-semver@10745038 classes/range.js, extending test/fixtures/range-parse.js.
        let options = Options {
            loose: true,
            ..Options::default()
        };
        let full = format!("01.2.3{}bb", "a.".repeat(124));
        assert_eq!(full.len(), crate::MAX_LENGTH);
        assert!(Range::parse_with(&full, options).is_ok());
        for prefix in ["~", "^", "1 - "] {
            let spec = format!("{prefix}{full}");
            assert!(Range::parse_with(&spec, options).is_err());
            assert!(Range::parse_with(&spec[..spec.len() - 1], options).is_ok());
        }
    }

    #[test]
    fn hyphen_ranges_keep_raw_full_bounds_until_comparator_parsing() {
        // npm/node-semver@10745038 classes/range.js hyphenReplace and replaceGTE0.
        for (spec, expected) in [
            ("v0.0.0 - 2.0.0", ">=0.0.0 <=2.0.0"),
            ("0.0.0 - 2.0.0", "<=2.0.0"),
            ("1 - =2.0.0-alpha", ">=1.0.0 <=2.0.0-alpha"),
            ("=1.2 - =2.0", ">=1.2.0 <2.1.0-0"),
        ] {
            assert_eq!(Range::parse(spec).unwrap().format(), expected, "{spec}");
        }
        assert!(Range::parse("1 - =2.0.0").is_err());
        assert!(Range::parse("=1.2.3 - 2.0.0").is_err());
        let options = Options {
            include_prerelease: true,
            ..Options::default()
        };
        let range = Range::parse_with("1 - =2.0.0", options).unwrap();
        assert_eq!(range.format(), ">=1.0.0-0 <2.0.1-0");
    }

    #[test]
    fn hyphen_ranges_match_before_comparator_whitespace_is_trimmed() {
        // npm/node-semver@10745038 classes/range.js hyphenReplace and
        // internal/re.js XRANGEPLAIN, extending test/fixtures/range-parse.js.
        for (spec, expected) in [
            ("v 1.2 - v 2.3", ">=1.2.0 <2.4.0-0"),
            ("= 1.2 - = 2.3", ">=1.2.0 <2.4.0-0"),
            ("1.2 - v 2.3.4-alpha", ">=1.2.0 <=2.3.4-alpha"),
            ("1.2 - 2.3 +build", ">=1.2.0 <2.4.0-0"),
            ("+build 1.2 - 2.3", ">=1.2.0 <2.4.0-0"),
            ("1.2.3 - +a 2.0.0", ">=1.2.3 <=2.0.0"),
            ("1.2.3  -  2.0.0", ">=1.2.3 <=2.0.0"),
        ] {
            assert_eq!(Range::parse(spec).unwrap().format(), expected, "{spec}");
        }
        let loose = Options {
            loose: true,
            ..Options::default()
        };
        for (spec, expected) in [
            ("v 1.2.3 - 2", "1.2.3 <3.0.0-0"),
            ("1.2 - v 2.3.4", ">=1.2.0 2.3.4"),
            ("v 1.2.3 - v 2.3.4", "1.2.3 2.3.4"),
            ("1.2.3 +a - 2.0.0", "1.2.3 2.0.0"),
            ("1.2.3 - 2.0.0 +a +b", "1.2.3 2.0.0"),
        ] {
            assert!(Range::parse(spec).is_err(), "{spec}");
            let range = Range::parse_with(spec, loose).unwrap();
            assert_eq!(range.format(), expected, "{spec}");
        }
    }

    // npm/node-semver 10745038 classes/range.js parseRange applies
    // COMPARATORLOOSE before constructing each full SemVer.
    #[test]
    fn loose_conjunctions_distinguish_length_errors_from_invalid_identifiers() {
        let options = Options {
            loose: true,
            ..Options::default()
        };
        for (part, limit) in [("a", 251), ("1", 256)] {
            for op in ["", ">=", "~", "^"] {
                let spec = |n| format!(">=1 {op}1.2.3-{}", part.repeat(n));
                assert!(Range::parse_with(&spec(250), options).is_ok());
                assert!(Range::parse_with(&spec(limit), options).is_err());
                assert!(!crate::satisfies_with("2.0.0", &spec(limit), options));
                let range = Range::parse_with(&spec(limit + 1), options).unwrap();
                assert_eq!(range.format(), ">=1.0.0");
            }
        }
    }

    #[test]
    fn loose_ranges_do_not_discard_numeric_overflow_in_conjunctions() {
        // npm/node-semver@10745038 test/fixtures/range-parse.js
        // MAX_SAFE_INTEGER + 1 cases with a second, valid comparator.
        let options = Options {
            loose: true,
            ..Options::default()
        };
        for bound in [
            "9007199254740992.0.0",
            "1.9007199254740992.0",
            "1.2.9007199254740992",
            "9007199254740992.x",
            "v9007199254740992.0.0",
            "~9007199254740992.0.0",
            "1.2.9007199254740992-beta",
        ] {
            let raw = format!("{bound} >=1");
            assert!(Range::parse_with(&raw, options).is_err(), "{raw}");
            assert!(!crate::satisfies_with("1.2.3", &raw, options), "{raw}");
        }
        for ignored in ["9007199254740992.bad", "~x.9007199254740992.1"] {
            let raw = format!("{ignored} >=1");
            let range = Range::parse_with(&raw, options).unwrap();
            assert_eq!(range.format(), ">=1.0.0", "{raw}");
        }
    }

    #[test]
    fn empty_sets_still_validate_later_expanded_bounds() {
        // npm/node-semver@10745038 test/fixtures/range-parse.js, extending
        // ">=1.2.3 <* <2.0.0" to bounds exceeding MAX_SAFE_INTEGER.
        for loose in [false, true] {
            for include_prerelease in [false, true] {
                let options = Options {
                    loose,
                    include_prerelease,
                };
                let valid = Range::parse_with(">=1.2.3 <* <2.0.0", options).unwrap();
                assert_eq!(valid.format(), "<0.0.0-0");
                for spec in [
                    "<* <=9007199254740991.x",
                    "<=9007199254740991.x <*",
                    "1 || >* ^9007199254740991.0.0",
                ] {
                    assert!(Range::parse_with(spec, options).is_err(), "{spec}");
                    assert!(!crate::satisfies_with("1.2.3", spec, options));
                }
            }
        }
    }

    // npm/node-semver@10745038 classes/range.js parseRange,
    // parseComparator and hyphenReplace with direct group inputs.
    #[test]
    fn direct_range_groups_split_comparators_on_js_whitespace() {
        let range = Range::parse("*").unwrap();
        for (raw, expected) in [
            (">=1.2.3\t<2.0.0", ">=1.2.3 <2.0.0"),
            (">=1.2.3\u{feff}<2.0.0", ">=1.2.3 <2.0.0"),
            ("1.2.3\t-\t2.0.0", ">=1.2.3 <=2.0.0"),
            ("^1.2.3\n~2.0.0", ">=1.2.3 <2.0.0-0 >=2.0.0 <2.1.0-0"),
            (" \t ", ""),
        ] {
            let group = range.parse_range(raw).unwrap();
            let words: Vec<_> = group.iter().map(ToString::to_string).collect();
            assert_eq!(words.join(" "), expected, "{raw}");
        }
        assert!(range.parse_range(">=1.2.3\u{85}<2.0.0").is_err());
        assert!(range.parse_range("1.2.3  - 2.0.0").is_err());
        assert!(range.parse_range("1.2.3 - 2.0.0  ").is_err());
    }

    // npm/node-semver@10745038 test/classes/range.js "cache" and
    // classes/range.js parseRange's early return on the null set.
    #[test]
    fn parse_range_shares_ordinary_groups_but_not_the_null_set() {
        let range = Range::parse("1.2.3").unwrap();
        let group = range.parse_range("1.2.3+build").unwrap();
        assert!(Arc::ptr_eq(&range.set[0], &group));
        assert!(range.parse_range("1 || 2").is_err());
        for raw in [" \t ", "+foo +bar", "+a +b +c"] {
            let blank = range.parse_range(raw).unwrap();
            assert_eq!(blank.len(), 1);
            assert_eq!(blank[0].to_string(), "");
            assert_eq!(Range::parse(raw).unwrap().format(), "");
        }
        let padded = range.parse_range(" 1.2.3 ").unwrap();
        assert!(!Arc::ptr_eq(&padded, &group));
        let same = range.parse_range(" 1.2.3+build ").unwrap();
        assert!(Arc::ptr_eq(&padded, &same));
        let plain = range.parse_range("1.x 2.x").unwrap();
        for raw in ["1.x\t2.x", "1.x  2.x"] {
            let spaced = range.parse_range(raw).unwrap();
            assert!(!Arc::ptr_eq(&plain, &spaced));
            assert_eq!(plain.len(), spaced.len());
        }
        for raw in ["<0.0.0-0", "<0.0.0-0 1.2.3"] {
            let first = range.parse_range(raw).unwrap();
            let second = range.parse_range(raw).unwrap();
            assert_eq!(first.len(), 1);
            assert_eq!(first[0].to_string(), "<0.0.0-0");
            assert!(!Arc::ptr_eq(&first, &second));
        }
        let options = Options {
            loose: true,
            ..Options::default()
        };
        let loose = Range::parse_with("*", options).unwrap();
        assert!(loose.parse_range("garbage").unwrap().is_empty());
        for raw in [" garbage", "garbage ", "  garbage  "] {
            let padded = loose.parse_range(raw).unwrap();
            assert_eq!(padded.len(), 1);
            assert_eq!(padded[0].to_string(), "");
        }
        assert_eq!(loose.parse_range("01.2.3").unwrap()[0].to_string(), "1.2.3");
    }

    // npm/node-semver 10745038 classes/range.js parseRange deduplicates
    // by Comparator.value, even when two numbers have equal precedence.
    #[test]
    fn long_comparator_lists_keep_first_positions_and_distinct_numeric_spellings() {
        let mut bounds: Vec<_> = (0..40).map(|n| format!(">=1.0.{n}")).collect();
        let extra = [
            ">=1.0.0+one",
            "<=1.0.0",
            ">=1.0.7+two",
            "1.2.3-9007199254740992",
            "1.2.3-9007199254740993",
            "=1.2.3-9007199254740992",
        ];
        let spec = format!("{} {}", bounds.join(" "), extra.join(" "));
        let range = Range::parse(&spec).unwrap();
        bounds.extend([extra[1], extra[3], extra[4]].map(String::from));
        assert_eq!(range.set[0].len(), 43);
        assert_eq!(range.to_string(), bounds.join(" "));
    }

    #[test]
    fn cache_keys_ignore_build_metadata_but_not_options() {
        // npm/node-semver@10745038 test/classes/range.js "cache", extended
        // to the build stripping that precedes Range.parseRange's cache key.
        for (left, right) in [
            ("1.2.3+first", "1.2.3+second"),
            ("~1.2.3+foo", "~1.2.3"),
            ("1.2.3+foo - 2.3.4+bar", "1.2.3 - 2.3.4"),
        ] {
            let a = Range::parse(left).unwrap();
            let b = Range::parse(right).unwrap();
            assert_eq!(a.raw, left);
            assert_eq!(b.raw, right);
            assert!(Arc::ptr_eq(&a.set[0], &b.set[0]));
            let loose = Options {
                loose: true,
                ..Options::default()
            };
            let c = Range::parse_with(left, loose).unwrap();
            assert!(!Arc::ptr_eq(&a.set[0], &c.set[0]));
        }
        let result = strip_build_metadata("1.2.3+build.4");
        assert!(matches!(result, Cow::Borrowed("1.2.3")));
    }

    #[test]
    fn warm_checks_borrow_the_spec_and_reuse_the_same_key() {
        let options = Options::default();
        let spec = ">=1.2.0 <2.0.0";
        let key = || {
            CACHE.with(|cache| {
                let cache = cache.borrow();
                let (o, raw) = cache.recent_key().unwrap();
                assert_eq!(*o, options);
                assert_eq!(raw.as_ref(), spec);
                Arc::clone(raw)
            })
        };
        assert!(matches!(normalize(spec), Cow::Borrowed(_)));
        assert!(crate::satisfies("1.3.0", spec));
        let original = key();
        for _ in 0..1024 {
            assert!(crate::satisfies("1.9.1", spec));
            assert!(!crate::satisfies("2.0.0", spec));
        }
        assert!(Arc::ptr_eq(&original, &key()));
    }

    #[test]
    fn predicate_matches_constructed_ranges_in_every_mode() {
        let specs = [
            "",
            "*",
            "^1",
            "1.2.3+build",
            "01.02.03",
            "v1.2.3",
            "invalid",
            ">1.1.0 invalid",
            "1.0 - 2.0",
            "~> 1.2",
            ">=1.2.3-rc.1 <2",
            "\u{feff}>=1.2.0\u{2003}\t \r\n<2\u{a0}",
            "<0.0.0-0 || ^1",
            "1 || *",
            "<0.0.0-0 || <0.0.0-0",
            "<0.0.0-0.1 || ^2",
            "1 || invalid",
            "1 || invalid || 2",
            "invalid || invalid",
            ">=1.2.3-rc.1 || *",
            "* || >=1.2.3-rc.1",
            ">=1.2.3-rc.1 || || invalid",
            "||",
            "1 || 2 || 3 || 4 || 5",
        ];
        for loose in [false, true] {
            for include_prerelease in [false, true] {
                let opts = Options {
                    loose,
                    include_prerelease,
                };
                for spec in specs {
                    let raw = spec
                        .split(whitespace)
                        .filter(|s| !s.is_empty())
                        .collect::<Vec<_>>()
                        .join(" ");
                    assert_eq!(normalize(spec).as_ref(), raw.as_str());
                    let range = Range::parse_with(spec, opts);
                    for version in [
                        "invalid",
                        "0.0.0-0",
                        "1.2.3-rc.2",
                        "1.2.3",
                        "1.3.0-beta",
                        "02.0.0",
                        "2.0.1",
                    ] {
                        let expected = range.as_ref().is_ok_and(|r| {
                            SemVer::parse_with(version, opts).is_ok_and(|v| r.test(&v))
                        });
                        assert_eq!(
                            crate::satisfies_with(version, spec, opts),
                            expected,
                            "{version} {spec:?} {opts:?}"
                        );
                    }
                }
            }
        }
    }
}

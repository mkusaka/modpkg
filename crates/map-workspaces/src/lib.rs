//! Port of @npmcli/map-workspaces/lib/index.js. See LICENSE.md.
use globset::{GlobBuilder, GlobMatcher};
use icu_collator::Collator;
use indexmap::{IndexMap, IndexSet};
use serde_json::Value;
use std::{
    fmt, fs,
    path::{Path, PathBuf},
    sync::LazyLock,
};
use walkdir::WalkDir;

pub type Workspaces = IndexMap<String, PathBuf>;

#[derive(Debug)]
pub struct Error {
    pub code: &'static str,
    pub message: String,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for Error {}

fn error(code: &'static str, message: impl Into<String>) -> Error {
    Error {
        code,
        message: message.into(),
    }
}

fn compile(pattern: &str) -> Result<GlobMatcher, Error> {
    compile_glob(pattern, false, false).map_err(|e| error("EWORKSPACESCONFIG", e.to_string()))
}

/// Compile the shared subset of minimatch used for workspace paths and
/// package files. Only retry invalid ranges, leaving other errors intact.
pub fn compile_glob(
    pattern: &str,
    escape: bool,
    nocase: bool,
) -> Result<GlobMatcher, globset::Error> {
    let build = |source: &str| {
        GlobBuilder::new(source)
            .literal_separator(true)
            .empty_alternates(true)
            .backslash_escape(escape)
            .case_insensitive(nocase)
            .allow_unclosed_class(true)
            .build()
    };
    let glob = build(pattern).or_else(|err| {
        if matches!(err.kind(), globset::ErrorKind::InvalidRange(_, _))
            && let Some(fixed) = ordered_ranges(pattern)
        {
            build(&fixed)
        } else {
            Err(err)
        }
    })?;
    Ok(glob.compile_matcher())
}

/// A single brace outside a class is literal in minimatch even next
/// to a comma. Skip patterns with escapes or additional braces.
pub fn lone_brace(source: &str) -> bool {
    source.find(['{', '}']).is_some_and(|i| {
        let start = source[..i].rfind(']').map_or(0, |j| j + 1);
        !source.contains('\\')
            && !source[i + 1..].contains(['{', '}'])
            && !source[start..i].contains('[')
    })
}

/// Minimatch parseClass discards descending pairs, not the entire class.
/// A class with no members never matches, even when negated. Use NUL,
/// which cannot occur in a file name. Leave escapes and nested classes alone.
pub fn ordered_ranges(mut pattern: &str) -> Option<String> {
    if pattern.contains('\\') {
        return None;
    }
    let mut fixed = String::with_capacity(pattern.len());
    while let Some((head, rest)) = pattern.split_once('[') {
        let (class, tail) = rest.split_once(']')?;
        let body = class.strip_prefix(['!', '^']).unwrap_or(class);
        if body.is_empty()
            || body.contains("--")
            || !body.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        {
            return None;
        }
        fixed.push_str(head);
        fixed.push('[');
        let mut members = String::new();
        let mut rest = body;
        while !rest.is_empty() {
            let bytes = rest.as_bytes();
            if bytes.len() >= 3 && bytes[1] == b'-' {
                if bytes[0] <= bytes[2] {
                    members.push_str(&rest[..3]);
                }
                rest = &rest[3..];
            } else {
                members.push(char::from(bytes[0]));
                rest = &rest[1..];
            }
        }
        if members.is_empty() {
            fixed.push('\0');
        } else {
            fixed.push_str(&class[..class.len() - body.len()]);
            fixed.push_str(&members);
        }
        fixed.push(']');
        pattern = tail;
    }
    fixed.push_str(pattern);
    Some(fixed)
}

// Preserve UTF-8 bytes in literal prefixes and suffixes. Only collapse
// the part consumed by an ASCII wildcard expression.
fn wildcard_parts<'a>(pat: &'a str, key: &'a str) -> Option<(&'a str, &'a str, &'a str)> {
    if pat.is_ascii() {
        return Some(("", key, ""));
    }
    let start = pat.find(['?', '*', '[', '{'])?;
    let last = pat.rfind(['?', '*', ']', '}'])?;
    if pat.contains('\\') || !pat.get(start..=last)?.is_ascii() {
        return None;
    }
    let (prefix, suffix) = (&pat[..start], &pat[last + 1..]);
    let subject = key.strip_prefix(prefix)?.strip_suffix(suffix)?;
    Some((prefix, subject, suffix))
}

/// Match the code units used by minimatch against globset's byte patterns.
/// Ordinary wildcards consume UTF-16 units. Named Unicode classes
/// enable scalar matching for the entire path component.
/// Reserve a byte outside ASCII so ordinary letters never look like NUL.
pub fn glob_match(matcher: &GlobMatcher, key: &str) -> bool {
    let pat = matcher.glob().glob();
    // POSIX punctuation includes ASCII symbols such as '+' in globset.
    // Minimatch uses Unicode P, so even an ASCII key can need projection.
    if key.is_ascii() && !pat.contains("[:punct:]")
        || !pat.contains(['?', '['])
        || pat.contains('\0')
    {
        return matcher.is_match(key);
    }
    let mut units = Vec::with_capacity(key.len());
    // A single globstar must consume exactly the excess components.
    // Leave ambiguous alignments to the original full-path matcher.
    if pat.contains('/')
        && (!pat.is_ascii() || pat.contains("[:"))
        && !pat.contains(['\\', '{', '}'])
        && pat.split('/').filter(|&s| s == "**").count() <= 1
    {
        let mut parts = key.split('/');
        let patterns = pat.split('/').flat_map(|pattern| {
            let width = if pattern == "**" {
                let depth = key.split('/').count();
                depth.saturating_sub(pat.matches('/').count())
            } else {
                1
            };
            std::iter::repeat_n(pattern, width)
        });
        for (i, pattern) in patterns.enumerate() {
            let Some(part) = parts.next() else {
                return false;
            };
            if i > 0 {
                units.push(b'/');
            }
            append_units(&mut units, pattern, part);
        }
        if parts.next().is_some() {
            return false;
        }
    } else {
        append_units(&mut units, pat, key);
    }
    matcher.is_match_candidate(&globset::Candidate::from_bytes(&units))
}

// One byte mapping can serve repeated occurrences of the same class,
// even when some are negated. Leave mixed or compound ranges intact.
fn repeated_class(mut body: &str) -> Option<&str> {
    let mut previous = None;
    loop {
        body = body.trim_start_matches(['*', '?']);
        if body.is_empty() {
            return previous;
        }
        let class = body.strip_prefix('[')?;
        let class = class.strip_prefix(['!', '^']).unwrap_or(class);
        let end = class.find("]]")? + 1;
        let name = &class[..end];
        if previous.is_some_and(|old| old != name) {
            return None;
        }
        previous = Some(name);
        body = &class[end + 1..];
    }
}

// globset expands POSIX classes to ASCII byte ranges. For a single
// Unicode class surrounded by ? or * we can project each scalar to a
// matching or nonmatching byte. Keep the literal prefix and suffix
// intact so this projection cannot turn a different name into a match.
fn append_class_units(units: &mut Vec<u8>, pat: &str, key: &str) -> Option<()> {
    use icu_properties::props::{GeneralCategory, GeneralCategoryGroup as Group};

    let start = pat.find(['?', '*', '['])?;
    let end = pat.rfind(['?', '*', ']'])? + 1;
    let name = repeated_class(pat.get(start..end)?)?;
    let letters = Group::Letter.union(Group::LetterNumber);
    let (group, matched) = match name {
        "[:alpha:]" => (letters, b'A'),
        "[:alnum:]" => (letters.union(Group::DecimalNumber), b'A'),
        "[:digit:]" => (Group::DecimalNumber, b'0'),
        "[:lower:]" => (Group::LowercaseLetter, b'a'),
        "[:upper:]" => (Group::UppercaseLetter, b'A'),
        "[:space:]" => (Group::Separator, b' '),
        "[:blank:]" => (Group::SpaceSeparator, b' '),
        "[:punct:]" => (Group::Punctuation, b'!'),
        "[:graph:]" => (Group::Separator.union(Group::Other), b'!'),
        _ => return None,
    };
    // Preserve the original bytes for globset to compare. ASCII stems
    // and extensions can differ in case when globSync enables nocase.
    if pat.contains(['{', '}', '\\']) {
        return None;
    }
    let (prefix, tail) = key.split_at_checked(start)?;
    let width = tail.len().checked_sub(pat.len() - end)?;
    let (subject, suffix) = tail.split_at_checked(width)?;
    let categories = icu_properties::CodePointMapData::<GeneralCategory>::new();
    units.extend_from_slice(prefix.as_bytes());
    units.extend(subject.chars().map(|c| {
        if c == '/' || c.is_ascii() && name != "[:punct:]" {
            return c as u8;
        }
        let category = categories.get(c);
        // Preserve opposite case for globset's case-insensitive mode.
        match (name, category) {
            ("[:lower:]", GeneralCategory::UppercaseLetter) => b'A',
            ("[:upper:]", GeneralCategory::LowercaseLetter) => b'a',
            _ if group.contains(category) != (name == "[:graph:]") => matched,
            _ => u8::MAX,
        }
    }));
    units.extend_from_slice(suffix.as_bytes());
    Some(())
}

fn append_units(units: &mut Vec<u8>, pat: &str, key: &str) {
    let named = pat.contains("[:") && !pat.contains('/');
    if named && append_class_units(units, pat, key).is_some() {
        return;
    }
    let Some((prefix, subject, suffix)) = wildcard_parts(pat, key) else {
        units.extend_from_slice(key.as_bytes());
        return;
    };
    units.extend_from_slice(prefix.as_bytes());
    if !pat.contains('/') && pat.contains("[:cntrl:]") {
        units.extend(subject.chars().map(|c| match c {
            '\0'..='\x7f' => c as u8,
            _ if c.is_control() => 0x7f,
            _ => u8::MAX,
        }));
    } else {
        for unit in subject.encode_utf16() {
            units.push(if unit < 128 { unit as u8 } else { u8::MAX });
        }
    }
    units.extend_from_slice(suffix.as_bytes());
}

/// The literal alternatives in a +(...) or *(...) path component.
/// Inventory queries and package publication both use minimatch groups.
pub struct RepeatedGroup {
    choices: Box<[Box<str>]>,
    optional: bool,
}

impl RepeatedGroup {
    pub fn new(body: &str, optional: bool) -> Option<Self> {
        if body.split('|').any(str::is_empty) {
            return None;
        }
        Some(Self {
            choices: body.split('|').map(Box::from).collect(),
            optional,
        })
    }

    pub fn is_match(&self, name: &str) -> bool {
        if name.is_empty() {
            return self.optional;
        }
        // A lone literal has only one possible repetition width.
        // Check complete byte chunks, including UTF-8 literals.
        if let [word] = self.choices.as_ref() {
            let mut chunks = name.as_bytes().chunks(word.len());
            return chunks.all(|s| s == word.as_bytes());
        }
        // Track all possible word boundaries instead of committing
        // to the first arm or backtracking through overlapping arms.
        let mut reachable = vec![false; name.len() + 1];
        reachable[0] = true;
        for (start, _) in name.char_indices() {
            if reachable[start] {
                for choice in &self.choices {
                    if name[start..].starts_with(choice.as_ref()) {
                        reachable[start + choice.len()] = true;
                    }
                }
            }
        }
        reachable[name.len()]
    }
}

// A wildcard cannot stand in for a leading dot. Filter each alternative
// independently, so {*,.hidden} cannot also select .cache.
enum Segment {
    Literal(Box<str>),
    Repeated(RepeatedGroup, Box<str>, Box<str>),
    Excluded(Box<[Segment]>, Box<str>, Box<str>),
    ExcludedGlob {
        stem: Box<str>,
        required: Box<GlobMatcher>,
        denied: Box<[GlobMatcher]>,
    },
    Star,
    Globstar,
    Pattern {
        matcher: Box<GlobMatcher>,
        dotted: Vec<GlobMatcher>,
    },
}

fn has_glob(source: &str) -> bool {
    source.contains(['*', '?', '[', '{'])
}

impl Segment {
    fn new(source: &str) -> Result<Self, Error> {
        // The complete glob is already compiled for discovery. Most
        // prefixes only need a literal or one-component wildcard check.
        match source {
            "*" => return Ok(Self::Star),
            "**" => return Ok(Self::Globstar),
            _ if !has_glob(source) => return Ok(Self::Literal(source.into())),
            _ => {}
        }
        let matcher = Box::new(compile(source)?);
        let mut dotted = Vec::new();
        if let Some(body) = source.strip_prefix('{')
            && let Some((choices, suffix)) = body.split_once('}')
        {
            for choice in choices.split(',') {
                // An empty alternative can expose a literal dot in the
                // suffix. Other alternatives keep their own dot rules.
                if explicit_dot(choice) || choice.is_empty() && explicit_dot(suffix) {
                    dotted.push(compile(&format!("{choice}{suffix}"))?);
                }
            }
        }
        Ok(Self::Pattern { matcher, dotted })
    }

    fn globstar(&self) -> bool {
        matches!(self, Self::Globstar)
    }

    fn matches(&self, name: &str) -> bool {
        self.match_at(name, true)
    }

    fn match_at(&self, name: &str, start: bool) -> bool {
        let hidden = start && name.starts_with('.');
        match self {
            Self::Literal(text) => text.as_ref() == name,
            Self::Excluded(choices, stem, suffix) => {
                if stem.is_empty() && hidden {
                    return false;
                }
                let Some(body) = name
                    .strip_prefix(stem.as_ref())
                    .and_then(|s| s.strip_suffix(suffix.as_ref()))
                else {
                    return false;
                };
                // Dot guards apply only at the start of the component.
                !choices.iter().any(|choice| choice.match_at(body, false))
            }
            Self::ExcludedGlob {
                stem,
                required,
                denied,
            } => {
                if stem.is_empty() && hidden {
                    return false;
                }
                name.strip_prefix(stem.as_ref()).is_some_and(|tail| {
                    let excluded = |arm: &GlobMatcher| glob_match(arm, tail);
                    glob_match(required, tail) && !denied.iter().any(excluded)
                })
            }
            Self::Repeated(group, stem, suffix) => name
                .strip_prefix(stem.as_ref())
                .and_then(|s| s.strip_suffix(suffix.as_ref()))
                .is_some_and(|body| group.is_match(body)),
            Self::Star | Self::Globstar => !hidden,
            Self::Pattern { matcher, dotted } => {
                if hidden && !explicit_dot(matcher.glob().glob()) {
                    return dotted.iter().any(|p| glob_match(p, name));
                }
                glob_match(matcher, name)
            }
        }
    }
}

fn explicit_dot(pattern: &str) -> bool {
    pattern.starts_with('.') || pattern.starts_with("[.]")
}

// glob() discovers directories; minimatch() checks lockfile keys without
// appending a directory separator. For example, "packages/**" includes
// packages itself on disk but only its descendants in a lockfile.
struct Pattern {
    full: GlobMatcher,
    parent: Option<GlobMatcher>,
    directory_only: bool,
    parts: Vec<Segment>,
    dotted_paths: Box<[Pattern]>,
}

// A brace choice spanning directories cannot be split into segments.
// Recheck explicit dot paths as whole arms, so a wildcard from another
// arm cannot grant access to a different hidden name.
fn dotted_paths(pattern: &str) -> Result<Box<[Pattern]>, Error> {
    let mut paths = Vec::new();
    if pattern.contains('.')
        && let Some((prefix, rest)) = pattern.split_once('{')
        && let Some((choices, suffix)) = rest.split_once('}')
        && choices.contains('/')
        && choices.contains(',')
        && !pattern.contains(['[', ']', '(', ')'])
        && !prefix.contains('}')
        && !choices.contains('{')
        && !suffix.contains(['{', '}'])
    {
        // Only expand one group and bound the total copied prefixes.
        let count = choices.split(',').count();
        let overhead = prefix.len() + suffix.len();
        if count <= 128 && overhead.saturating_mul(count) <= 65_536 {
            for choice in choices.split(',') {
                let arm = format!("{prefix}{choice}{suffix}");
                if arm.starts_with('.') || arm.contains("/.") {
                    paths.push(Pattern::new(&arm)?);
                }
            }
        }
    }
    Ok(paths.into_boxed_slice())
}

// Translate adjacent one-of and optional extglobs independently. Keep
// them as brace groups rather than enumerating the Cartesian product.
fn extglob_segment(mut segment: &str, result: &mut String) -> Option<()> {
    if segment.contains("**") {
        return None;
    }
    let simple = |s: &str| {
        // Preserve complete classes beside an extglob. An unmatched
        // bracket could put the opening parenthesis inside the class.
        // A complete brace choice or numeric sequence can be used on
        // either side. Reject split groups and nested alternatives.
        let mut class = false;
        let mut brace = false;
        for c in s.chars() {
            match c {
                '[' if !class => class = true,
                ']' if class => class = false,
                '!' | '^' if class => {}
                '{' if !class && !brace => brace = true,
                '}' if !class && brace => brace = false,
                ',' if !class && brace => {}
                _ if c.is_alphanumeric() || "-_.*?@".contains(c) => {}
                _ => return false,
            }
        }
        !class && !brace
    };
    while let Some((before, rest)) = segment.split_once('(') {
        let optional = before.ends_with('?');
        let prefix = before.strip_suffix(['@', '?'])?;
        let (body, suffix) = rest.split_once(')')?;
        // Keep classes inside individual arms. A pipe within a class
        // is a literal, so never turn a split class into alternatives.
        if !simple(prefix)
            || body.contains(['(', ')', '{', '}', ','])
            || body.contains(['[', ']']) && !body.split('|').all(simple)
        {
            return None;
        }
        result.push_str(prefix);
        if body.trim_matches('|').is_empty() {
            // Inline empty groups contribute no characters. Do not
            // collapse a full path segment or create a new globstar.
            let at_start = result.is_empty() || result.ends_with('/');
            if at_start && !suffix.starts_with(|c: char| c.is_alphanumeric())
                || result.ends_with('*') && suffix.starts_with('*')
            {
                return None;
            }
            segment = suffix;
            continue;
        }
        if optional || body.contains('|') {
            result.push('{');
            if optional {
                result.push(',');
            }
            result.push_str(&body.replace('|', ","));
            result.push('}');
        } else {
            // Never combine adjacent stars into a globstar.
            if result.ends_with('*') && body.starts_with('*')
                || body.ends_with('*') && suffix.starts_with('*')
            {
                return None;
            }
            result.push_str(body);
        }
        segment = suffix;
    }
    if !simple(segment) {
        return None;
    }
    result.push_str(segment);
    Some(())
}

fn one_of_segments(source: &str) -> std::borrow::Cow<'_, str> {
    if !source.contains("@(") && !source.contains("?(") {
        return source.into();
    }
    let mut result = String::with_capacity(source.len());
    for (index, segment) in source.split('/').enumerate() {
        if index > 0 {
            result.push('/');
        }
        let start = result.len();
        if extglob_segment(segment, &mut result).is_none() {
            result.truncate(start);
            result.push_str(segment);
        }
    }
    result.into()
}

/// Translate bounded minimatch sequences into globset alternatives
/// shared by workspace discovery, package files and ignore rules.
pub fn brace_range(pattern: &str) -> Option<String> {
    if !pattern.contains('{') {
        return None;
    }
    // Keep independent alternatives in glob syntax. Bound the product
    // of generated alternatives without constructing their Cartesian list.
    let mut rest = pattern;
    let mut result = String::with_capacity(pattern.len());
    let last_comma = pattern.rfind(',');
    let mut literal_tail = false;
    let mut remaining = 128usize;
    let mut changed = false;
    while let Some((prefix, body)) = rest.split_once('{') {
        let (range, suffix) = body.split_once('}')?;
        // A closed character class before this group is independent.
        // Do not rewrite a brace inside a class such as [{].
        let in_class = prefix.rsplit(']').next()?.contains('[');
        if in_class || prefix.contains('}') || range.contains('{') {
            return None;
        }
        result.push_str(prefix);
        // A dollar prefix protects just this group in brace-expansion.
        // A later sequence still expands after the closing brace.
        if prefix.ends_with('$') {
            result.push_str("[{]");
            result.push_str(range);
            result.push_str("[}]");
            changed = true;
        } else if range.contains(',') {
            result.push('{');
            result.push_str(range);
            result.push('}');
        } else if literal_tail || !sequence_body(range) {
            // brace-expansion stops at a singleton unless a later
            // comma group restarts expansion. A preceding sequence
            // stays expanded, even when the rest is literal.
            literal_tail = last_comma.is_none_or(|i| i < pattern.len() - suffix.len());
            result.push_str("[{]");
            result.push_str(range);
            result.push_str("[}]");
            changed = true;
        } else {
            let replacement = sequence(range)?;
            remaining /= 1 + replacement.matches(',').count();
            if remaining == 0 {
                return None;
            }
            result.push_str(&replacement);
            changed = true;
        }
        rest = suffix;
    }
    if !changed || rest.contains('}') {
        return None;
    }
    result.push_str(rest);
    Some(result)
}

// brace-expansion leaves mixed endpoints, words and invalid strides
// inside literal braces. Keep that distinct from a valid range which
// exceeded the expansion limit.
fn sequence_body(range: &str) -> bool {
    let Some((start, rest)) = range.split_once("..") else {
        return false;
    };
    let (end, step) = rest.split_once("..").unwrap_or((rest, "1"));
    let number = |s: &str| {
        let s = s.strip_prefix('-').unwrap_or(s);
        !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
    };
    let letter = |s: &str| s.len() == 1 && s.as_bytes()[0].is_ascii_alphabetic();
    number(step) && (number(start) && number(end) || letter(start) && letter(end))
}

fn sequence(range: &str) -> Option<String> {
    let mut parts = range.split("..");
    let start = parts.next()?;
    let end = parts.next()?;
    let stride = parts.next().unwrap_or("1");
    if stride.len() > 15 || stride.contains('+') {
        return None;
    }
    // brace-expansion's expandSequence clamps zero strides to one.
    let step = stride.parse::<i64>().ok()?.abs().max(1);
    if parts.next().is_some() || !start.is_ascii() || start.len() > 15 {
        return None;
    }
    let (common, last) = start.split_at(start.len().checked_sub(1)?);
    // Crossing a decimal boundary needs alternatives instead of a
    // character class. Bound the expansion before allocating any names.
    if (start.starts_with('-') || start.len() != end.len() || !end.starts_with(common))
        && end.len() <= 15
        && !start.starts_with('+')
        && !end.starts_with('+')
    {
        let a = start.parse::<i64>().ok()?;
        let b = end.parse::<i64>().ok()?;
        // Both endpoints are limited to 15 characters, including the sign.
        let count = 1 + (a - b).abs() / step;
        if count > 128 {
            return None;
        }
        let padded = |s: &str| {
            let digits = s.strip_prefix('-').unwrap_or(s);
            digits.len() > 1 && digits.starts_with('0')
        };
        // brace-expansion checks all three fields for zero padding,
        // but uses only the endpoints to determine the output width.
        let width = if padded(start) || padded(end) || padded(stride) {
            start.len().max(end.len())
        } else {
            0
        };
        let mut out = String::new();
        if count > 1 {
            out.push('{');
        }
        for i in 0..count {
            if i > 0 {
                out.push(',');
            }
            let delta = i * step;
            let n = if a > b { a - delta } else { a + delta };
            out.push_str(&format!("{n:0width$}"));
        }
        if count > 1 {
            out.push('}');
        }
        return Some(out);
    }
    let &[b] = end.strip_prefix(common)?.as_bytes() else {
        return None;
    };
    let a = last.as_bytes()[0];
    let numbers =
        common.bytes().all(|c| c.is_ascii_digit()) && a.is_ascii_digit() && b.is_ascii_digit();
    let letters = common.is_empty() && a.is_ascii_alphabetic() && b.is_ascii_alphabetic();
    if !numbers && !letters {
        return None;
    }
    // A stride wider than an ASCII class still selects its first endpoint.
    let step = u8::try_from(step).unwrap_or(u8::MAX);
    let choices: String = (a.min(b)..=a.max(b))
        .filter(|c| c.abs_diff(a).is_multiple_of(step))
        .map(char::from)
        .collect();
    if letters && a.is_ascii_uppercase() != b.is_ascii_uppercase() {
        // brace-expansion walks ASCII across the case boundary. The
        // backslash expands to an empty alternative, never a separator.
        let mut out = String::from("{");
        for (i, ch) in choices.chars().enumerate() {
            if i != 0 {
                out.push(',');
            }
            match ch {
                '[' => out.push_str("[[]"),
                '\\' => {}
                _ => out.push(ch),
            }
        }
        out.push('}');
        return Some(out);
    }
    Some(format!("{common}[{choices}]"))
}

/// npm/cli 7acc3775 minimatch levelOneOptimize reduces ordinary
/// segments before ".." lexically, even if the directory is absent.
/// Never traverse a parent. Preserve leading ".." and globstar cases.
pub fn fold_parents(source: &str) -> Option<String> {
    if !source.contains("/..") {
        return None;
    }
    if source.contains(['{', '}', '[', ']']) || source.starts_with('#') {
        return None;
    }
    let mut parts = Vec::new();
    let mut changed = false;
    for part in source.split('/') {
        let previous = parts.last().copied().unwrap_or("");
        if part == ".." && !matches!(previous, "" | "." | ".." | "**") {
            parts.pop();
            changed = true;
        } else {
            // An unpaired parent is literal. Later ordinary pairs are
            // still reducible, even when the pattern begins outside cwd.
            parts.push(part);
        }
    }
    changed.then(|| parts.join("/"))
}

impl Pattern {
    // Keep the original strings for appendNegatedPatterns comparisons.
    fn workspace(source: &str) -> Result<Self, Error> {
        Self::new(fold_parents(source).as_deref().unwrap_or(source))
    }

    fn new(source: &str) -> Result<Self, Error> {
        let source = one_of_segments(source);
        // Without a comma or sequence, braces are literal in minimatch.
        // Avoid interpreting a single alternative as the unbraced sibling.
        let translated = if lone_brace(&source)
            || source.contains(['{', '}'])
                && !source.contains([',', '[', ']'])
                && !source.contains("..")
        {
            Some(source.replace('{', "[{]").replace('}', "[}]"))
        } else {
            brace_range(&source)
        };
        let source = translated.as_deref().unwrap_or(&source);
        let mut pattern = source.trim_end_matches('/');
        // Consecutive terminal globstars have only one parent boundary.
        while let Some(prefix) = pattern.strip_suffix("/**") {
            if prefix != "**" && !prefix.ends_with("/**") {
                break;
            }
            pattern = prefix;
        }
        let full = compile(pattern)?;
        let parent = pattern
            .strip_suffix("/**")
            .filter(|s| has_glob(s))
            .map(compile)
            .transpose()?;
        // A brace alternative can span a slash. Keep full-path matching
        // for those patterns rather than treating the pieces as globs.
        let parts = pattern
            .split('/')
            .map(Segment::new)
            .collect::<Result<Vec<_>, _>>()
            .unwrap_or_default();
        Ok(Self {
            full,
            parent,
            directory_only: source.ends_with('/'),
            parts,
            dotted_paths: dotted_paths(pattern)?,
        })
    }

    fn comment(&self) -> bool {
        self.full.glob().glob().starts_with('#')
    }

    fn lock_match(&self, key: &str) -> bool {
        if self.comment() {
            return false;
        }
        if key.is_empty() {
            return matches!(self.full.glob().glob(), "" | "**");
        }
        // minimatch slashSplit also applies to the candidate. Keep the
        // original lock key for callers that index package metadata.
        let collapsed;
        let key = if !key.starts_with('/') && key.contains("//") {
            collapsed = collapse_slashes(key);
            &collapsed
        } else {
            key
        };
        !self.directory_only && glob_match(&self.full, key) && self.visible(key, true)
    }

    // appendNegatedPatterns treats a positive declaration as a path
    // before it is compiled. minimatch only changes its slashes on Windows.
    fn matches_declaration(&self, declaration: &str) -> bool {
        if cfg!(windows) && declaration.contains('\\') {
            self.lock_match(&declaration.replace('\\', "/"))
        } else {
            self.lock_match(declaration)
        }
    }

    fn directory_match(&self, key: &str) -> bool {
        self.ignore_match(key) && self.visible(key, false)
    }

    // glob's Ignore class always matches dot directories on disk. The
    // virtual implementation uses minimatch's ordinary dot rules instead.
    fn ignore_match(&self, key: &str) -> bool {
        glob_match(&self.full, key)
            || self.parent.as_ref().map_or_else(
                || self.full.glob().glob().strip_suffix("/**") == Some(key),
                |p| glob_match(p, key),
            )
    }

    fn visible(&self, key: &str, virtual_key: bool) -> bool {
        if !key.starts_with('.') && !key.contains("/.") {
            return true;
        }
        if self.dotted_paths.is_empty() {
            return self.prefix_match(key, virtual_key);
        }
        self.dotted_paths.iter().any(|arm| {
            if virtual_key {
                arm.lock_match(key)
            } else {
                arm.directory_match(key)
            }
        })
    }

    // npm orders the discovered directories with minimatch({partial:true}).
    // A key may therefore be a prefix of an earlier, more specific pattern.
    // A globstar can absorb all remaining ordinary components, but never
    // a dot directory. Hidden names require an explicit dotted component.
    fn prefix_match(&self, key: &str, virtual_key: bool) -> bool {
        let mut parts = self.parts.iter().peekable();
        for name in key.split('/') {
            if parts.peek().is_some_and(|p| p.globstar()) {
                if !name.starts_with('.') {
                    continue;
                }
                // A simple globstar walk skips dot entries. Once a
                // separate segment has matched the parent, glob can
                // enter an explicitly named dot directory normally.
                let mut direct = true;
                let found = parts.any(|part| {
                    if part.matches(name) {
                        return true;
                    }
                    direct = part.globstar();
                    false
                });
                if !found || (!virtual_key && direct && !parts.clone().any(Segment::globstar)) {
                    return false;
                }
            } else if !parts.next().is_some_and(|p| p.matches(name)) {
                return false;
            }
        }
        true
    }
}

fn collapse_slashes(path: &str) -> String {
    let mut value = String::with_capacity(path.len());
    for ch in path.chars() {
        if ch != '/' || !value.ends_with('/') {
            value.push(ch);
        }
    }
    value
}

/// Match a complete inventory path without filesystem traversal. This uses
/// the same minimatch segment and dot rules as virtual workspace discovery.
pub struct PathPattern {
    compiled: Pattern,
    extended: bool,
    basename: bool,
    brace_arms: Vec<Pattern>,
}

// Minimatch expands braces before recognizing globstars and folding
// parents. Only expand one simple group, bounding the total copied
// prefixes and suffixes as in dotted_paths.
fn brace_arms(pattern: &str) -> Option<Vec<Pattern>> {
    let (prefix, rest) = pattern.split_once('{')?;
    let (choices, suffix) = rest.split_once('}')?;
    if prefix.contains('}')
        || suffix.contains(['{', '}'])
        || choices.contains('{')
        || pattern.contains(['[', ']', '(', ')'])
        || !choices.contains(',')
        || !choices.contains('/') && !pattern.contains("/..")
    {
        return None;
    }
    let count = choices.split(',').count();
    let overhead = prefix.len() + suffix.len();
    if count > 128 || overhead.saturating_mul(count) > 65_536 {
        return None;
    }
    choices
        .split(',')
        .map(|choice| Pattern::workspace(&format!("{prefix}{choice}{suffix}")).ok())
        .collect()
}

impl PathPattern {
    pub fn new(pattern: &str) -> Result<Self, Error> {
        // minimatch collapses separator runs. They can also arise when
        // npm converts a backslash before a glob operator into a slash.
        let collapsed;
        let pattern = if pattern.contains("//") {
            collapsed = collapse_slashes(pattern);
            &collapsed
        } else {
            pattern
        };
        let folded = fold_parents(pattern);
        let pattern = folded.as_deref().unwrap_or(pattern);
        let mut compiled = Pattern::new(pattern).or_else(|err| {
            // minimatch leaves unmatched braces literal. A selector parser
            // may have consumed the comma and everything following it.
            if pattern.contains(['{', '}']) {
                Pattern::new(&pattern.replace('{', "[{]").replace('}', "[}]"))
            } else {
                Err(err)
            }
        })?;
        // Only inventory queries use these extensions. Do not change
        // workspace discovery, directory traversal, or script selection.
        let mut extended = false;
        for (part, source) in compiled.parts.iter_mut().zip(pattern.split('/')) {
            let Some((prefix, rest)) = source.split_once('(') else {
                continue;
            };
            let Some(stem) = prefix.strip_suffix(['+', '*', '?', '!']) else {
                continue;
            };
            let Some((body, suffix)) = rest.split_once(')') else {
                continue;
            };
            // Anchor literal ends without backtracking over adjacent globs.
            // Inline ?() already passes through one_of_segments.
            let literal = |s: &str| {
                s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
            };
            let inline = !stem.is_empty() || !suffix.is_empty();
            if !literal(stem) || prefix.ends_with('?') && inline {
                continue;
            }
            if body.contains(['(', ')', '[', ']', '{', '}', ',', '\\'])
                || body.split('|').any(str::is_empty)
            {
                continue;
            }
            if !literal(suffix) {
                // Minimatch includes the suffix in every negative arm.
                // !(test).* excludes test.min.js as well as test.js.
                // Bound the expansion when a long suffix follows many arms.
                let simple = suffix
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_.*?".contains(&b));
                let extensions = suffix
                    .strip_prefix(".@(")
                    .and_then(|tail| tail.strip_suffix(')'))
                    .is_some_and(|list| list.split('|').all(|s| !s.is_empty() && literal(s)));
                if (simple || extensions)
                    && prefix.ends_with('!')
                    && !suffix.contains("**")
                    && suffix.len().saturating_mul(body.split('|').count()) <= 65_536
                {
                    let suffix = one_of_segments(suffix);
                    let required = Box::new(compile(&format!("*{suffix}"))?);
                    let denied = body
                        .split('|')
                        .map(|arm| compile(&format!("{arm}{suffix}")))
                        .collect::<Result<_, _>>()?;
                    *part = Segment::ExcludedGlob {
                        stem: stem.into(),
                        required,
                        denied,
                    };
                    extended = true;
                }
                continue;
            }
            if prefix.ends_with('!') {
                let choices = body
                    .split('|')
                    .map(Segment::new)
                    .collect::<Result<_, _>>()?;
                *part = Segment::Excluded(choices, stem.into(), suffix.into());
                extended = true;
                continue;
            }
            if body.contains(['*', '?']) {
                continue;
            }
            // A standalone ?() accepts one arm in a nonempty path
            // component. *() can also leave only its literal suffix.
            *part = if prefix.ends_with('?') {
                if body.contains('|') {
                    Segment::new(&format!("{{{}}}", body.replace('|', ",")))?
                } else {
                    Segment::Literal(body.into())
                }
            } else {
                let Some(group) = RepeatedGroup::new(body, prefix.ends_with('*')) else {
                    continue;
                };
                Segment::Repeated(group, stem.into(), suffix.into())
            };
            extended = true;
        }
        // A brace choice can have both a basename and a path arm.
        // With literal separators, only slash-free arms can match a
        // basename. Globstars need the complete path for dot guards.
        let basename = !pattern.contains('/')
            || pattern.contains('{') && pattern.contains(',') && !pattern.contains("**");
        let brace_arms = if pattern.contains("/..") || !basename && pattern.contains("**") {
            brace_arms(pattern).unwrap_or_default()
        } else {
            Vec::new()
        };
        Ok(Self {
            compiled,
            extended,
            basename,
            brace_arms,
        })
    }

    /// Minimatch applies matchBase after coalescing separators and
    /// reducing parent segments. A directory marker still counts.
    pub fn matches_basename(&self, path: &str) -> bool {
        if !self.basename && self.brace_arms.is_empty() {
            return false;
        }
        let name = path.rsplit('/').next().unwrap_or_default();
        if self.basename {
            return self.is_match(name);
        }
        self.brace_arms
            .iter()
            .any(|arm| !arm.full.glob().glob().contains('/') && arm.lock_match(name))
    }

    pub fn is_match(&self, key: &str) -> bool {
        if !self.brace_arms.is_empty() {
            return self.brace_arms.iter().any(|arm| arm.lock_match(key));
        }
        if !self.extended {
            return glob_match(&self.compiled.full, key) && self.compiled.visible(key, true);
        }
        // With no globstar each segment consumes exactly one component.
        // Reject a mismatched prefix without constructing the DP rows.
        if !self.compiled.parts.iter().any(Segment::globstar) {
            let mut names = key.split('/');
            for part in &self.compiled.parts {
                if !names.next().is_some_and(|name| part.matches(name)) {
                    return false;
                }
            }
            return names.next().is_none();
        }
        // Globstar consumes zero or more non-dot components. Update the
        // same row backwards for ordinary one-component transitions.
        let names: Vec<_> = key.split('/').collect();
        let mut matched = vec![false; names.len() + 1];
        matched[0] = true;
        for (pos, part) in self.compiled.parts.iter().enumerate() {
            if part.globstar() {
                // A trailing /** matches descendants, not the directory
                // itself. Internal globstars may consume zero components.
                if pos + 1 == self.compiled.parts.len() {
                    matched[names.len()] = false;
                }
                for (idx, name) in names.iter().enumerate() {
                    matched[idx + 1] |= matched[idx] && !name.starts_with('.');
                }
            } else {
                for (idx, name) in names.iter().enumerate().rev() {
                    matched[idx + 1] = matched[idx] && part.matches(name);
                }
                matched[0] = false;
            }
        }
        matched[names.len()]
    }
}

/// A parent selector from npm/cli lib/utils/get-workspaces.js. Like
/// minimatch, a wildcard cannot consume a hidden workspace or ancestor.
pub struct WorkspaceParent(Pattern);

// minimatch coalesces slash runs but retains explicit dot segments and
// trailing directory markers. Normalize before comparing negated patterns.
fn workspace_pattern(source: &str) -> String {
    let mut pattern = String::with_capacity(source.len() + 2);
    for ch in source.chars() {
        if matches!(ch, '/' | '\\') {
            if !pattern.ends_with('/') {
                pattern.push('/');
            }
        } else {
            pattern.push(ch);
        }
    }
    pattern
}

impl WorkspaceParent {
    pub fn new(filter: &str) -> Result<Self, Error> {
        let mut pattern = workspace_pattern(filter);
        if !pattern.ends_with('/') {
            pattern.push('/');
        }
        pattern.push('*');
        Pattern::new(&pattern).map(Self)
    }

    pub fn is_match(&self, relative: &Path) -> bool {
        let key = relative.to_string_lossy();
        #[cfg(windows)]
        let key = key.replace('\\', "/");
        self.0.lock_match(&key)
    }
}

#[derive(Default)]
struct Patterns {
    patterns: Vec<Pattern>,
    negated: Vec<Pattern>,
}

// virtual() and glob's Ignore pass patterns directly to minimatch.
// Only positive disk patterns set windowsPathsNoEscape.
fn minimatch_pattern(source: &str) -> String {
    if !source.contains('\\') {
        return workspace_pattern(source);
    }
    let mut result = String::with_capacity(source.len());
    let mut chars = source.chars();
    let mut group = None;
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                // Do not turn a quoted operator or opening parenthesis
                // into an extglob when one_of_segments runs later.
                Some('@') if chars.as_str().starts_with('(') => result.push_str("[@]"),
                Some('(') if result.ends_with(['@', '?']) => result.push_str("[(]"),
                Some('*') => result.push_str("[*]"),
                Some('?') => result.push_str("[?]"),
                Some('#') => result.push_str("[#]"),
                Some(',') if group.is_some() => result.push_str("[,]"),
                Some('[') => result.push_str("[[]"),
                Some('{') => result.push_str("[{]"),
                Some('}') => result.push_str("[}]"),
                Some('/') => result.push_str("\\/"),
                Some(other) => result.push(other),
                None => result.push('\\'),
            }
        } else if c != '/' || !result.ends_with('/') {
            // brace-expansion protects quoted commas before deciding
            // whether a group has more than one alternative.
            if c == '{' {
                group = Some(result.len());
            } else if c == '}'
                && let Some(start) = group.take()
            {
                let body = &result[start + 1..];
                if body.contains("[,]") && body.split("[,]").all(|s| !s.contains(',')) {
                    result.replace_range(start..=start, "[{]");
                    result.push_str("[}]");
                    continue;
                }
            }
            result.push(c);
        }
    }
    result
}

fn append_negated_patterns(
    items: &[Value],
    normalize: fn(&str) -> String,
) -> Result<Patterns, Error> {
    let mut negated = Vec::<Pattern>::new();
    let mut positive = Vec::new();
    for item in items {
        let input = item.as_str().ok_or_else(|| {
            let reason = if item.is_null() {
                "Cannot read properties of null (reading 'match')"
            } else {
                "pattern.match is not a function"
            };
            error("EWORKSPACESCONFIG", reason)
        })?;
        let pattern = input.trim_start_matches('!');
        let negate = (input.len() - pattern.len()) % 2 == 1;
        let pattern = pattern
            .strip_prefix("./")
            .unwrap_or(pattern)
            .trim_start_matches('/');
        if negate {
            negated.push(Pattern::workspace(&minimatch_pattern(pattern))?);
        } else {
            // appendNegatedPatterns advances its index after splicing a
            // matching exclusion. Keep the next entry unconditionally,
            // without repeatedly shifting the remaining vector.
            let mut skip = false;
            negated.retain(|n| {
                skip = !skip && n.matches_declaration(pattern);
                !skip
            });
            positive.push(pattern);
        }
    }
    positive.retain(|p| !negated.iter().any(|n| n.matches_declaration(p)));
    Ok(Patterns {
        patterns: positive
            .iter()
            .map(|p| Pattern::workspace(&normalize(p)))
            .collect::<Result<_, _>>()?,
        negated,
    })
}

fn workspace_items(pkg: &Value) -> Result<&[Value], Error> {
    let Some(workspaces) = pkg.get("workspaces") else {
        return Ok(&[]);
    };
    if workspaces.is_null() {
        return Err(error(
            "EWORKSPACESCONFIG",
            "Cannot read properties of null (reading 'packages')",
        ));
    }
    workspaces
        .get("packages")
        .and_then(Value::as_array)
        .or_else(|| workspaces.as_array())
        .map(Vec::as_slice)
        .ok_or_else(|| error("EWORKSPACESCONFIG", "workspaces config expects an Array"))
}

fn get_patterns(pkg: &Value) -> Result<Patterns, Error> {
    append_negated_patterns(workspace_items(pkg)?, workspace_pattern)
}

fn get_package_name(pkg: &Value, path: &Path) -> String {
    if let Some(name) = pkg
        .get("name")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        return name.to_owned();
    }
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    if let Some(scope) = path
        .parent()
        .and_then(Path::file_name)
        .and_then(|s| s.to_str())
        .filter(|s| s.starts_with('@'))
    {
        format!("{scope}/{name}")
    } else {
        name.into_owned()
    }
}

pub fn map_virtual(lockfile: &Value, cwd: &Path) -> Result<Workspaces, Error> {
    map_virtual_from(lockfile, |key| Ok(cwd.join(key)))
}

fn map_virtual_from(
    lockfile: &Value,
    join: impl Fn(&str) -> Result<PathBuf, Error>,
) -> Result<Workspaces, Error> {
    if missing(lockfile) {
        return Err(error(
            "EMAPWORKSPACESLOCKFILE",
            "mapWorkspaces.virtual missing lockfile info",
        ));
    }
    let packages = match lockfile.get("packages") {
        Some(Value::Object(packages)) => packages,
        Some(Value::Null) => {
            return Err(error(
                "EWORKSPACESCONFIG",
                "Cannot read properties of null (reading '')",
            ));
        }
        _ => return Ok(Workspaces::new()),
    };
    virtual_entries_from(
        packages.get("").unwrap_or(&Value::Null),
        packages.iter().map(|(path, value)| (path.as_str(), value)),
        join,
    )
}

/// Match borrowed package records using the effective root manifest. The
/// caller supplies entries in lockfile order, including the root if present.
/// Apply exclusions once before processing the ordered positive patterns.
pub fn map_virtual_entries<'a>(
    root: &Value,
    entries: impl Iterator<Item = (&'a str, &'a Value)>,
    cwd: &Path,
) -> Result<Workspaces, Error> {
    virtual_entries_from(root, entries, |key| Ok(cwd.join(key)))
}

fn virtual_entries_from<'a>(
    root: &Value,
    entries: impl Iterator<Item = (&'a str, &'a Value)>,
    join: impl Fn(&str) -> Result<PathBuf, Error>,
) -> Result<Workspaces, Error> {
    let patterns = append_negated_patterns(workspace_items(root)?, minimatch_pattern)?;
    if patterns.patterns.is_empty() {
        return Ok(Workspaces::new());
    }
    let single = patterns.patterns.len() == 1;
    let mut candidates = Vec::new();
    for (key, pkg) in entries {
        if key.split('/').any(|s| s == "node_modules")
            || patterns.negated.iter().any(|n| n.lock_match(key))
            || single && !patterns.patterns[0].lock_match(key)
        {
            continue;
        }
        // Object.keys(packages) visits array indices before other keys.
        let index = if key.starts_with('+') || key.len() > 1 && key.starts_with('0') {
            u32::MAX
        } else {
            key.parse::<u32>().unwrap_or(u32::MAX)
        };
        candidates.push((index, key, pkg));
    }
    if !candidates.is_sorted_by_key(|entry| entry.0) {
        candidates.sort_by_key(|entry| entry.0);
    }
    let mut results = IndexMap::new();
    for pattern in patterns.patterns {
        for &(_, key, pkg) in &candidates {
            if single || pattern.lock_match(key) {
                let path = join(key)?;
                // getPackageName reads pkg.name after path.join. A null
                // record has no properties, unlike an unnamed object.
                if pkg.is_null() {
                    return Err(error(
                        "EWORKSPACESCONFIG",
                        "Cannot read properties of null (reading 'name')",
                    ));
                }
                let name = get_package_name(pkg, &path);
                results.insert(path, name);
            }
        }
    }
    Ok(results
        .into_iter()
        .map(|(path, name)| (name, path))
        .collect())
}

pub fn map_workspaces(pkg: &Value, cwd: &Path, ignore: &[&str]) -> Result<Workspaces, Error> {
    map_with_reader(pkg, cwd, ignore, |path| fs::read(path))
}

// A broad glob includes ordinary build directories. Avoid descending only
// when a subtree cannot yield a match. In particular, !target excludes the
// directory itself, while !target/** also excludes all its descendants.
fn workspace_entries<'a>(
    cwd: &'a Path,
    patterns: &'a Patterns,
) -> impl Iterator<Item = Result<walkdir::DirEntry, walkdir::Error>> + 'a {
    let mut roots = IndexSet::<&str>::new();
    let literals_only = patterns.patterns.iter().all(|pattern| {
        if let Some(Segment::Literal(name)) = pattern.parts.first() {
            roots.insert(name.as_ref());
            true
        } else {
            false
        }
    });
    // A literal prefix followed by /** excludes the entire subtree at
    // any depth. Never apply this shortcut to a bare directory exclusion.
    let mut excluded = IndexSet::new();
    let mut deepest = 0;
    for pattern in &patterns.negated {
        let Some(prefix) = pattern.full.glob().glob().strip_suffix("/**") else {
            continue;
        };
        if has_glob(prefix) || prefix.split('/').any(|s| matches!(s, "" | "." | "..")) {
            continue;
        }
        excluded.insert(Path::new(prefix));
        deepest = deepest.max(pattern.parts.len().saturating_sub(1));
    }
    let allow_hidden = patterns.patterns.iter().any(|pattern| {
        let source = pattern.full.glob().glob();
        source != "." && source.contains('.')
    });
    // A common packages/* declaration stops at the workspace root. Count
    // all separators for brace alternatives and leave globstars and
    // arbitrary character classes on the unbounded walk.
    let depth = patterns.patterns.iter().try_fold(0usize, |depth, pattern| {
        let source = pattern.full.glob().glob();
        if source.contains("**") || source.contains('[') {
            return None;
        }
        Some(depth.max(source.split('/').count()))
    });
    let mut walk = WalkDir::new(cwd);
    if let Some(depth) = depth {
        walk = walk.max_depth(depth);
    }
    walk.into_iter().filter_entry(move |entry| {
        if !entry.file_type().is_dir() {
            return false;
        }
        if entry.depth() == 0 {
            return true;
        }
        let name = entry.file_name().to_string_lossy();
        let name: &str = &name;
        if name == "node_modules" || (!allow_hidden && name.starts_with('.')) {
            return false;
        }
        if entry.depth() == 1 && literals_only && !roots.contains(name) {
            return false;
        }
        if entry.depth() > deepest {
            return true;
        }
        let relative = entry.path().strip_prefix(cwd).expect("walk rooted in cwd");
        !excluded.contains(relative)
    })
}

/// Read the package fields needed for workspace discovery. Config skips
/// invalid ancestors, while errors in matched members must propagate.
pub fn workspace_manifest(manifest: &Path, bytes: &[u8]) -> Result<Value, Error> {
    // @npmcli/package-json parses through json-parse-even-better-errors,
    // which consumes a single leading UTF-8 byte order mark.
    let source = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    // read-package.js reads the manifest in UTF-8 text mode. Invalid
    // bytes become U+FFFD before JSON parsing, as in PackageJson::load.
    let text = String::from_utf8_lossy(source);
    let pkg: Value = serde_json::from_str(&text).map_err(|e| {
        let message = match modpkg_package_json::blank_json_error(source) {
            Some(reason) => format!("Invalid package.json: JSONParseError: {reason}"),
            None => format!("{}: {e}", manifest.display()),
        };
        error("EJSONPARSE", message)
    })?;
    // normalize() rejects missing content and cannot inspect dependency
    // fields on primitives. Arrays still reach the folder-name fallback.
    if !pkg.is_object() && !pkg.is_array() {
        return Err(error(
            "EJSONPARSE",
            format!("{}: expected a package object", manifest.display()),
        ));
    }
    // asyncSteps interpolates pkgId before looking at any bin fields.
    modpkg_package_json::check_id_fields(&pkg).map_err(|e| error("EINVALIDPACKAGEDATA", e))?;
    // map-workspaces calls PackageJson.normalize before selecting names.
    // Validate bin arrays and non-string directory declarations here.
    // Discovering workspaces does not need to walk valid bin directories.
    let array = pkg["bin"].is_array();
    let directory = &pkg["directories"]["bin"];
    if array || (!directory.is_null() && !directory.is_string()) {
        let path = manifest.parent().unwrap_or_else(|| Path::new("."));
        let mut package = modpkg_package_json::PackageJson::create(path);
        package.content = pkg;
        package.normalize_steps(&["binDir"], None).map_err(|e| {
            let code = if array {
                "ERR_INVALID_ARG_TYPE"
            } else {
                "EINVALIDPACKAGEDATA"
            };
            error(code, e)
        })?;
        return Ok(package.content);
    }
    Ok(pkg)
}

fn map_with_reader(
    pkg: &Value,
    cwd: &Path,
    ignore: &[&str],
    read: impl FnMut(&Path) -> std::io::Result<Vec<u8>>,
) -> Result<Workspaces, Error> {
    if missing(pkg) {
        return Err(error("EMAPWORKSPACESPKG", "mapWorkspaces missing pkg info"));
    }
    map_patterns_with_reader(get_patterns(pkg)?, cwd, ignore, read)
}

// glob Ignore.add uses minimatch level two, then strips leading ./
// components. A terminal dot is literal unless followed by a slash.
fn disk_ignore(source: &str, directory_only: bool) -> Result<Pattern, Error> {
    if source.starts_with('/') || source.contains('\\') {
        return Pattern::new(source);
    }
    let mut parts = source.split('/').peekable();
    let mut pattern = String::with_capacity(source.len());
    while let Some(part) = parts.next() {
        if part.is_empty() || part == "." && (directory_only || parts.peek().is_some()) {
            continue;
        }
        if !pattern.is_empty() {
            pattern.push('/');
        }
        pattern.push_str(part);
    }
    Pattern::workspace(&pattern)
}

fn map_patterns_with_reader(
    mut patterns: Patterns,
    cwd: &Path,
    ignore: &[&str],
    mut read: impl FnMut(&Path) -> std::io::Result<Vec<u8>>,
) -> Result<Workspaces, Error> {
    if patterns.patterns.is_empty() {
        return Ok(Workspaces::new());
    }
    // glob walks terminal dot components as the directory itself, which
    // passes the subsequent partial minimatch ordering step. Negative
    // patterns and virtual lockfile matching do not get this treatment.
    for pattern in &mut patterns.patterns {
        let raw = pattern.full.glob().glob();
        let directory = raw.trim_end_matches("/.");
        if directory.len() != raw.len() && !directory.is_empty() {
            *pattern = Pattern::new(directory)?;
        }
    }
    // Exclusion ordering is already settled. Normalize disk-only
    // ignore rules now, leaving virtual matching and re-inclusion intact.
    for pattern in &mut patterns.negated {
        let raw = pattern.full.glob().glob();
        if raw.starts_with("./")
            || raw.contains("/./")
            || pattern.directory_only && raw.ends_with("/.")
        {
            *pattern = disk_ignore(raw, pattern.directory_only)?;
        }
    }
    for p in ignore {
        if p.contains('\\') {
            let escaped = minimatch_pattern(p);
            patterns.negated.push(disk_ignore(&escaped, false)?);
        } else {
            patterns.negated.push(disk_ignore(p, false)?);
        }
    }
    let mut matches = Vec::new();
    for entry in workspace_entries(cwd, &patterns) {
        let entry = entry.map_err(|e| error("EIO", e.to_string()))?;
        let key = if entry.depth() == 0 {
            ".".to_owned()
        } else {
            entry
                .path()
                .strip_prefix(cwd)
                .expect("walk rooted in cwd")
                .to_string_lossy()
                .replace('\\', "/")
        };
        let positive = &patterns.patterns;
        if !patterns.negated.iter().any(|n| n.ignore_match(&key))
            && let Some(full) = positive.iter().position(|p| p.directory_match(&key))
        {
            // glob treats a leading hash literally. The minimatch pass
            // that orders discovered directories treats it as a comment,
            // so only another pattern can admit that directory.
            let order = if positive[full].comment() {
                let Some(index) = positive.iter().position(|p| {
                    !p.comment() && (p.prefix_match(&key, false) || p.directory_match(&key))
                }) else {
                    continue;
                };
                index
            } else {
                positive[..full]
                    .iter()
                    .position(|p| !p.comment() && p.prefix_match(&key, false))
                    .unwrap_or(full)
            };
            matches.push((order, key, entry.into_path()));
        }
    }
    // map-workspaces sorts glob results with localeCompare('en') before
    // grouping by declaration. Virtual maps keep the lockfile's key order.
    if matches.len() > 1 {
        static ENGLISH: LazyLock<icu_collator::CollatorBorrowed<'static>> = LazyLock::new(|| {
            let locale = icu_locale_core::locale!("en");
            Collator::try_new(locale.into(), Default::default())
                .expect("compiled English collation data")
        });
        let collator = LazyLock::force(&ENGLISH);
        matches.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| collator.compare(&a.1, &b.1)));
    }
    // The first location is already the final result for a unique name.
    // Allocate path sets only for conflicts, in first-sighting order.
    let mut result = Workspaces::new();
    let mut conflicts = std::collections::BTreeMap::<usize, IndexSet<PathBuf>>::new();
    for (_, _, path) in matches {
        let manifest = path.join("package.json");
        if manifest.is_symlink()
            && !manifest
                .canonicalize()
                .is_ok_and(|p| cwd.canonicalize().is_ok_and(|root| p.starts_with(root)))
        {
            return Err(error(
                "EINVALIDLOCATION",
                "workspace package.json points outside the project",
            ));
        }
        let bytes = match read(&manifest) {
            Ok(bytes) => bytes,
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
                ) =>
            {
                continue;
            }
            Err(e) => {
                use std::io::ErrorKind;

                if e.kind() == ErrorKind::IsADirectory
                    || (cfg!(windows)
                        && e.kind() == ErrorKind::PermissionDenied
                        && manifest.symlink_metadata().is_ok_and(|m| m.is_dir()))
                {
                    let message = modpkg_package_json::MANIFEST_IS_DIRECTORY;
                    return Err(error("EISDIR", message.trim_start_matches("EISDIR: ")));
                }
                return Err(error("EIO", format!("{}: {e}", manifest.display())));
            }
        };
        let pkg = workspace_manifest(&manifest, &bytes)?;
        let name = get_package_name(&pkg, &path);
        match result.entry(name) {
            indexmap::map::Entry::Vacant(entry) => {
                entry.insert(path);
            }
            indexmap::map::Entry::Occupied(entry) if entry.get() != &path => {
                conflicts.entry(entry.index()).or_default().insert(path);
            }
            indexmap::map::Entry::Occupied(_) => {}
        }
    }
    if !conflicts.is_empty() {
        let mut errors = vec!["must not have multiple workspaces with the same name".to_owned()];
        for (index, paths) in conflicts {
            let (name, first) = result.get_index(index).expect("workspace already recorded");
            errors.push(format!(
                "package '{name}' has conflicts in the following paths:"
            ));
            errors.push(format!("    {}", first.display()));
            errors.extend(paths.iter().map(|p| format!("    {}", p.display())));
        }
        return Err(error("EDUPLICATEWORKSPACE", errors.join("\n")));
    }
    Ok(result)
}

// Keep the JS options envelope separate from the typed entry points above.
// A missing pkg or lockfile is distinct from an empty package object.
fn options_cwd(options: &Value) -> Result<PathBuf, Error> {
    match &options["cwd"] {
        v if missing(v) => std::env::current_dir().map_err(|e| error("EIO", e.to_string())),
        Value::String(cwd) => Ok(PathBuf::from(cwd)),
        _ => Err(error(
            "EWORKSPACESCONFIG",
            "opts.cwd.startsWith is not a function",
        )),
    }
}

fn missing(value: &Value) -> bool {
    value.is_null() || value == false || value == "" || value.as_f64() == Some(0.0)
}

/// Accept the options object used by @npmcli/map-workspaces.
pub fn map_workspaces_with_options(options: &Value) -> Result<Workspaces, Error> {
    let pkg = &options["pkg"];
    if missing(pkg) {
        return Err(error("EMAPWORKSPACESPKG", "mapWorkspaces missing pkg info"));
    }
    // mapWorkspaces returns before getGlobOpts when there is no work.
    // Parse the declaration first, so invalid patterns win over bad ignores.
    let patterns = get_patterns(pkg)?;
    if patterns.patterns.is_empty() && patterns.negated.is_empty() {
        return Ok(Workspaces::new());
    }
    let ignore = match &options["ignore"] {
        value if missing(value) => vec![],
        // getGlobOpts spreads opts.ignore into a fresh array. JS strings
        // iterate by Unicode code point, while array items stay intact.
        Value::String(s) => s
            .char_indices()
            .map(|(i, ch)| &s[i..i + ch.len_utf8()])
            .collect(),
        Value::Array(values) => values
            .iter()
            .map(|v| {
                v.as_str()
                    .ok_or_else(|| error("EWORKSPACESCONFIG", "invalid pattern"))
            })
            .collect::<Result<_, _>>()?,
        _ => {
            return Err(error(
                "EWORKSPACESCONFIG",
                "(opts.ignore || []) is not iterable",
            ));
        }
    };
    let cwd = options_cwd(options)?;
    map_patterns_with_reader(patterns, &cwd, &ignore, |path| fs::read(path))
}

pub fn map_virtual_with_options(options: &Value) -> Result<Workspaces, Error> {
    let lock = &options["lockfile"];
    if missing(lock) {
        return Err(error(
            "EMAPWORKSPACESLOCKFILE",
            "mapWorkspaces.virtual missing lockfile info",
        ));
    }
    // In virtual() path.join first reads cwd when a pattern matches.
    // Do not substitute the current directory for an invalid argument.
    let cwd = &options["cwd"];
    if !missing(cwd) && !cwd.is_string() {
        return map_virtual_from(lock, |_| {
            let received = match cwd {
                Value::Array(_) => "an instance of Array".to_owned(),
                Value::Object(_) => "an instance of Object".to_owned(),
                Value::Bool(b) => format!("type boolean ({b})"),
                _ => {
                    let label = modpkg_package_json::field_label(cwd)
                        .map_err(|e| error("ERR_INVALID_ARG_TYPE", e))?;
                    format!("type number ({label})")
                }
            };
            Err(error(
                "ERR_INVALID_ARG_TYPE",
                format!(r#"The "path" argument must be of type string. Received {received}"#),
            ))
        });
    }
    map_virtual(lock, &options_cwd(options)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    // npm/cli 7acc3775 @npmcli/map-workspaces/lib/index.js uses minimatch
    // without windowsPathsNoEscape for virtual lockfile patterns.
    #[test]
    fn lockfile_backslashes_quote_characters_instead_of_separating_folders() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let mut lock = workspace_fixture(root, &["packages/a", "packagesa"]);
        lock["packages"][""]["workspaces"] = json!([r"packages\a"]);
        let disk = map_workspaces(&lock["packages"][""], root, &[]).unwrap();
        assert_eq!(disk.into_keys().collect::<Vec<_>>(), ["packages/a"]);
        let names = |lock: &Value| {
            let result = map_virtual(lock, root).unwrap();
            result.into_keys().collect::<Vec<_>>()
        };
        assert_eq!(names(&lock), ["packagesa"]);
        lock["packages"]["packages*"] = json!({"name": "literal"});
        lock["packages"][""]["workspaces"] = json!([r"packages\*"]);
        assert_eq!(names(&lock), ["literal"]);
        lock["packages"][""]["workspaces"] = json!(["packages?", r"!packages\*"]);
        assert_eq!(names(&lock), ["packagesa"]);
    }

    // npm/cli 7acc3775 @npmcli/map-workspaces getGlobOpts passes both
    // ignore sources to glob's Ignore without windowsPathsNoEscape.
    #[test]
    fn disk_exclusions_keep_minimatch_backslash_quoting() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let mut lock = workspace_fixture(root, &["packages/a", "packagesa"]);
        lock["packages"][""]["workspaces"] = json!(["packages*", "packages/*", r"!packages\a"]);
        let disk = map_workspaces(&lock["packages"][""], root, &[]).unwrap();
        let virtual_map = map_virtual(&lock, root).unwrap();
        assert_eq!(disk, virtual_map);
        assert_eq!(disk.into_keys().collect::<Vec<_>>(), ["packages/a"]);

        let pkg = json!({"workspaces":["packages*", "packages/*"]});
        let ignored = map_workspaces(&pkg, root, &[r"packages\a"]).unwrap();
        assert_eq!(ignored, virtual_map);
    }

    // npm/cli 7acc3775 @npmcli/map-workspaces virtual() and minimatch
    // AST.fromGlob: a quoted parenthesis does not start an extglob.
    #[test]
    fn quoted_lockfile_groups_preserve_other_wildcards() {
        let mut lock = json!({"packages":{"":{}}});
        for name in ["a", "b", "@(a|b)", "?(a|b)", "x(a|b)"] {
            lock["packages"][format!("p/{name}")] = json!({"name":name});
        }
        for (pattern, expected) in [
            ("p/@(a|b)", vec!["a", "b"]),
            (r"p/\@(a|b)", vec!["@(a|b)"]),
            (r"p/@\(a|b)", vec!["@(a|b)"]),
            (r"p/\?(a|b)", vec!["?(a|b)"]),
            (r"p/?\(a|b)", vec!["@(a|b)", "?(a|b)", "x(a|b)"]),
        ] {
            lock["packages"][""]["workspaces"] = json!([pattern]);
            let result = map_virtual(&lock, Path::new(".")).unwrap();
            assert_eq!(result.into_keys().collect::<Vec<_>>(), expected, "{pattern}");
        }
    }

    // npm/cli 7acc3775 @npmcli/map-workspaces/lib/index.js,
    // appendNegatedPatterns compares the authored escape, not the
    // three characters in its internal globset spelling "[?]".
    #[test]
    fn virtual_exclusion_order_uses_the_authored_pattern_text() {
        let mut lock = json!({"packages":{
            "":{},
            "pkg/abc":{"name":"excluded"},
            "pkg/?":{"name":"quoted"}
        }});
        for patterns in [
            json!(["pkg/*", "!pkg/???", r"pkg/\?"]),
            json!([r"pkg/\?", "!pkg/???"]),
        ] {
            lock["packages"][""]["workspaces"] = patterns;
            let result = map_virtual(&lock, Path::new(".")).unwrap();
            assert_eq!(result.into_keys().collect::<Vec<_>>(), ["quoted"]);
        }
    }

    // npm/cli 7acc3775 @npmcli/map-workspaces.virtual passes escapes
    // through minimatch to brace-expansion's escapeBraces.
    #[test]
    fn quoted_lockfile_commas_do_not_start_new_alternatives() {
        let mut lock = json!({"packages":{"":{}}});
        for name in ["a", "b", "c", "a,b", "{a,b}"] {
            lock["packages"][format!("p/{name}")] = json!({"name":name});
        }
        for (pattern, expected) in [
            (r"p/{a\,b,c}", vec!["c", "a,b"]),
            (r"p/{a\,b}", vec!["{a,b}"]),
            (r"p/\{a,b\}", vec!["{a,b}"]),
        ] {
            lock["packages"][""]["workspaces"] = json!([pattern]);
            let result = map_virtual(&lock, Path::new(".")).unwrap();
            assert_eq!(result.into_keys().collect::<Vec<_>>(), expected, "{pattern}");
        }
    }

    // npm/cli 7acc3775 @npmcli/map-workspaces/lib/index.js and
    // minimatch braceExpand test dot guards independently per arm.
    #[test]
    fn brace_choices_spanning_directories_match_only_explicit_dot_paths() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let names = [
            "packages/a",
            ".hidden/b",
            ".hidden/.inner/d",
            "extras/.nested/c",
            ".scratch/e",
        ];
        let mut lock = workspace_fixture(root, &names);
        let both = vec![".hidden/b", "packages/a"];
        for (patterns, expected) in [
            (json!(["{packages/*,.hidden/*}"]), both.clone()),
            (json!(["{*/*,.hidden/b}"]), both),
            (
                json!(["{.hidden/b,extras/.nested/*}"]),
                vec![".hidden/b", "extras/.nested/c"],
            ),
            (
                json!(["{.hidden/*,extras/.nested/*}", "!{.hidden/b,packages/*}"]),
                vec!["extras/.nested/c"],
            ),
        ] {
            lock["packages"][""]["workspaces"] = patterns;
            let disk = map_workspaces(&lock["packages"][""], root, &[]).unwrap();
            let cached = map_virtual(&lock, root).unwrap();
            for result in [disk, cached] {
                let mut keys = result.into_keys().collect::<Vec<_>>();
                keys.sort_unstable();
                assert_eq!(keys, expected);
            }
        }
    }

    fn workspace_fixture(root: &Path, names: &[&str]) -> Value {
        let mut lock = json!({"packages":{"":{}}});
        for &name in names {
            let dir = root.join(name);
            fs::create_dir_all(&dir).unwrap();
            let pkg = json!({"name":name});
            fs::write(dir.join("package.json"), pkg.to_string()).unwrap();
            lock["packages"][name] = pkg;
        }
        lock
    }

    // npm/cli 7acc3775 @npmcli/map-workspaces/lib/index.js uses glob
    // plus partial minimatch on disk, but ordinary minimatch in virtual().
    #[test]
    fn only_positive_disk_patterns_walk_terminal_dot_components() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let mut lock = workspace_fixture(root, &["one", "two", ".hidden"]);
        for (patterns, expected) in [
            (json!(["*/."]), vec!["one", "two"]),
            (json!(["one/./."]), vec!["one"]),
            (json!(["*/./", "!two"]), vec!["one"]),
            (json!([".hidden/."]), vec![".hidden"]),
            (json!(["two/.", "one/."]), vec!["two", "one"]),
        ] {
            lock["packages"][""]["workspaces"] = patterns;
            let disk = map_workspaces(&lock["packages"][""], root, &[]).unwrap();
            assert_eq!(disk.into_keys().collect::<Vec<_>>(), expected);
            assert!(map_virtual(&lock, root).unwrap().is_empty());
        }
        lock["packages"][""]["workspaces"] = json!(["*", "!two/."]);
        let disk = map_workspaces(&lock["packages"][""], root, &[]).unwrap();
        let cached = map_virtual(&lock, root).unwrap();
        for result in [disk, cached] {
            assert_eq!(result.into_keys().collect::<Vec<_>>(), ["one", "two"]);
        }
    }

    // npm/cli 7acc3775 @npmcli/map-workspaces/lib/index.js guards
    // missing opts.pkg and opts.lockfile before checking the patterns.
    #[test]
    fn typed_entries_reject_falsy_documents_but_accept_empty_objects() {
        let root = Path::new(".");
        for doc in [Value::Null, json!(false), json!(0), json!("")] {
            let disk = map_workspaces(&doc, root, &[]).unwrap_err();
            let lock = map_virtual(&doc, root).unwrap_err();
            assert_eq!(disk.code, "EMAPWORKSPACESPKG");
            assert_eq!(lock.code, "EMAPWORKSPACESLOCKFILE");
        }
        assert!(map_workspaces(&json!({}), root, &[]).unwrap().is_empty());
        assert!(map_virtual(&json!({}), root).unwrap().is_empty());
    }

    // npm/cli 7acc3775 @npmcli/map-workspaces/lib/index.js getGlobOpts
    // spreads the ignore value after falling back to [] for falsy options.
    #[test]
    fn ignore_option_distinguishes_strings_from_arrays() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        workspace_fixture(root, &["a", "b", "ab", "c"]);
        let mut opts = json!({"cwd":root,"pkg":{"workspaces":["*"]}});
        for (ignore, expected) in [
            (json!("ab"), vec!["ab", "c"]),
            (json!(["ab"]), vec!["a", "b", "c"]),
            (json!(false), vec!["a", "ab", "b", "c"]),
            (json!(0), vec!["a", "ab", "b", "c"]),
            (json!(""), vec!["a", "ab", "b", "c"]),
        ] {
            opts["ignore"] = ignore;
            let disk = map_workspaces_with_options(&opts).unwrap();
            assert_eq!(disk.into_keys().collect::<Vec<_>>(), expected);
        }
    }

    // npm/cli 7acc3775 @npmcli/map-workspaces/lib/index.js passes
    // explicit ignores and negated patterns through glob Ignore.add.
    #[test]
    fn disk_ignores_normalize_dot_segments_after_pattern_ordering() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let mut lock = workspace_fixture(root, &["pkg/a", "pkg/b", "pkg/a/c"]);
        let pkg = json!({"workspaces":["pkg/*","pkg/*/*"]});
        for rule in ["pkg//a", "./pkg/a", "pkg/./a", "pkg/absent/../a"] {
            let disk = map_workspaces(&pkg, root, &[rule]).unwrap();
            assert_eq!(disk.into_keys().collect::<Vec<_>>(), ["pkg/b", "pkg/a/c"]);
        }
        let all = vec!["pkg/a", "pkg/b", "pkg/a/c"];
        for (rule, expected) in [
            ("!pkg/./a", vec!["pkg/b", "pkg/a/c"]),
            ("!pkg/./a/**", vec!["pkg/b"]),
            ("!pkg/a/.", all.clone()),
            ("!pkg/a/./", vec!["pkg/b", "pkg/a/c"]),
        ] {
            lock["packages"][""]["workspaces"] = json!(["pkg/*", "pkg/*/*", rule]);
            let disk = map_workspaces(&lock["packages"][""], root, &[]).unwrap();
            let cached = map_virtual(&lock, root).unwrap();
            assert_eq!(disk.into_keys().collect::<Vec<_>>(), expected, "{rule}");
            assert_eq!(cached.into_keys().collect::<Vec<_>>(), all, "{rule}");
        }
    }

    // npm/cli 7acc3775 @npmcli/map-workspaces/lib/index.js:
    // localeCompare('en') is lexical, and each call regroups independently.
    #[test]
    fn repeated_walks_use_english_order_within_each_pattern() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let names = ["z", "B", "a2", "a10"];
        let mut lock = workspace_fixture(root, &names);
        for (patterns, expected) in [
            (json!(["*"]), ["a10", "a2", "B", "z"]),
            (json!(["B", "*"]), ["B", "a10", "a2", "z"]),
            (json!(["z", "B", "*"]), ["z", "B", "a10", "a2"]),
        ] {
            lock["packages"][""]["workspaces"] = patterns;
            let disk = map_workspaces(&lock["packages"][""], root, &[]).unwrap();
            assert_eq!(disk.into_keys().collect::<Vec<_>>(), expected);
        }
    }

    // npm/cli 7acc3775 @npmcli/map-workspaces/lib/index.js uses glob on
    // disk and minimatch for virtual entries, both with brace expansion.
    #[test]
    fn workspace_patterns_keep_empty_brace_and_optional_extglob_alternatives() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let names = ["pkg", "pkg-dev", "pkg-extra", "pre-pkg"];
        let mut lock = workspace_fixture(root, &names);
        for (patterns, expected) in [
            // npm/cli 7acc3775 passes empty extglob branches to both
            // glob (disk) and minimatch (virtual lockfiles).
            (json!(["pkg@()"]), vec!["pkg"]),
            (json!(["@()pkg"]), vec!["pkg"]),
            (json!(["?()pkg"]), vec!["pkg"]),
            (json!(["@(|)pkg-dev"]), vec!["pkg-dev"]),
            (json!(["pkg*", "!@()pkg-dev"]), vec!["pkg", "pkg-extra"]),
            (json!(["pkg@(-dev|)"]), vec!["pkg", "pkg-dev"]),
            (json!(["pkg@(|-dev)"]), vec!["pkg", "pkg-dev"]),
            (json!(["pkg?(-dev|)"]), vec!["pkg", "pkg-dev"]),
            (json!(["pkg*", "!pkg@(-dev|)"]), vec!["pkg-extra"]),
            (json!(["pkg{,-dev}"]), vec!["pkg", "pkg-dev"]),
            (json!(["pkg*", "!pkg{,-dev}"]), vec!["pkg-extra"]),
            (json!(["pkg?(-dev)"]), vec!["pkg", "pkg-dev"]),
            (json!(["?(pre-)pkg"]), vec!["pkg", "pre-pkg"]),
            (json!(["pkg*", "!pkg?(-dev)"]), vec!["pkg-extra"]),
        ] {
            lock["packages"][""]["workspaces"] = patterns;
            let disk = map_workspaces(&lock["packages"][""], root, &[]).unwrap();
            let cached = map_virtual(&lock, root).unwrap();
            for result in [disk, cached] {
                assert_eq!(result.into_keys().collect::<Vec<_>>(), expected);
            }
        }
    }

    // npm/cli 7acc3775 @npmcli/map-workspaces/lib/index.js uses glob
    // for disk discovery and minimatch for virtual workspace keys.
    #[test]
    fn recursive_workspace_patterns_enter_explicit_hidden_children_of_matched_parents() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let mut lock = json!({"packages":{"":{}}});
        for (parent, name) in [("a", "one"), ("b", "two"), ("n/a", "three")] {
            let key = format!("packages/{parent}/.hidden/{name}");
            let dir = root.join(&key);
            fs::create_dir_all(&dir).unwrap();
            let pkg = json!({"name":name});
            fs::write(dir.join("package.json"), pkg.to_string()).unwrap();
            lock["packages"][key] = pkg;
        }
        let all = ["one", "two", "three"];
        for pattern in [
            "packages/**/a/.hidden/*",
            "packages/**/@(a|b)/.hidden/*",
            "packages/**/*/.hidden/*",
            "packages/**/.hidden/*",
        ] {
            lock["packages"][""]["workspaces"] = json!([pattern]);
            let disk = map_workspaces(&lock["packages"][""], root, &[]).unwrap();
            let cached = map_virtual(&lock, root).unwrap();
            let expected = if pattern == "packages/**/a/.hidden/*" {
                vec!["one", "three"]
            } else {
                all.to_vec()
            };
            assert_eq!(
                cached.into_keys().collect::<Vec<_>>(),
                expected,
                "{pattern}"
            );
            if pattern == "packages/**/.hidden/*" {
                assert!(disk.is_empty());
            } else {
                assert_eq!(disk.into_keys().collect::<Vec<_>>(), expected, "{pattern}");
            }
        }
    }

    // npm/cli 7acc3775 @npmcli/map-workspaces/lib/index.js uses glob
    // and minimatch with inclusive brace sequences in either direction.
    #[test]
    fn workspace_brace_ranges_include_endpoints_and_apply_exclusions() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let names = [
            "pkg01", "pkg02", "pkg03", "pkg1", "pkg2", "pkg3", "pkg4", "pkga", "pkgb", "pkgc",
            "pkgd",
        ];
        let mut lock = workspace_fixture(root, &names);
        let subset = json!(["pkg{1..4}", "!pkg{3..2}"]);
        for (patterns, expected) in [
            (json!(["pkg{3..1}"]), vec!["pkg1", "pkg2", "pkg3"]),
            (json!(["pkg{a..b}"]), vec!["pkga", "pkgb"]),
            (json!(["pkg{01..03}"]), vec!["pkg01", "pkg02", "pkg03"]),
            (json!(["pkg{03..01..-2}"]), vec!["pkg01", "pkg03"]),
            (json!(["pkg{d..a..2}"]), vec!["pkgb", "pkgd"]),
            (subset, vec!["pkg1", "pkg4"]),
        ] {
            lock["packages"][""]["workspaces"] = patterns;
            let disk = map_workspaces(&lock["packages"][""], root, &[]).unwrap();
            let cached = map_virtual(&lock, root).unwrap();
            for result in [disk, cached] {
                assert_eq!(result.into_keys().collect::<Vec<_>>(), expected);
            }
        }
    }

    // npm/cli 7acc3775 @npmcli/map-workspaces/lib/index.js uses minimatch
    // brace expansion. The sign counts toward the width of padded numbers.
    #[test]
    fn workspace_ranges_cross_zero_with_signed_padding() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let names = ["p-01", "p-02", "p-2", "p0", "p000", "p001", "p002", "p2"];
        let mut lock = workspace_fixture(root, &names);
        for (pattern, expected) in [
            ("p{-02..02..2}", ["p-02", "p000", "p002"]),
            ("p{2..-2..-2}", ["p-2", "p0", "p2"]),
        ] {
            lock["packages"][""]["workspaces"] = json!([pattern]);
            let disk = map_workspaces(&lock["packages"][""], root, &[]).unwrap();
            let cached = map_virtual(&lock, root).unwrap();
            for result in [disk, cached] {
                assert_eq!(result.into_keys().collect::<Vec<_>>(), expected);
            }
        }
        assert!(super::brace_range("x{-99999999999999..1}").is_none());
    }

    // npm/cli 7acc3775 @npmcli/map-workspaces/lib/index.js disk glob
    // and virtual minimatch agree across the transition from 9 to 10.
    #[test]
    fn workspace_ranges_cross_decimal_boundaries() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let names = ["p08", "p09", "p10", "p11", "p12", "p8", "p9"];
        let mut lock = workspace_fixture(root, &names);
        for (patterns, expected) in [
            (json!(["p{08..12..2}"]), vec!["p08", "p10", "p12"]),
            (json!(["p{8..12..02}"]), vec!["p08", "p10", "p12"]),
            (json!(["p{12..8..-02}"]), vec!["p08", "p10", "p12"]),
            (json!(["p{11..8..2}"]), vec!["p11", "p9"]),
            (json!(["p{8..11}", "!p{9..10}"]), vec!["p11", "p8"]),
            (json!(["p{08..12..99}"]), vec!["p08"]),
        ] {
            lock["packages"][""]["workspaces"] = patterns;
            let disk = map_workspaces(&lock["packages"][""], root, &[]).unwrap();
            let cached = map_virtual(&lock, root).unwrap();
            for result in [disk, cached] {
                assert_eq!(result.into_keys().collect::<Vec<_>>(), expected);
            }
        }
        assert!(super::brace_range("x{1..999999999999999}").is_none());
    }

    // npm/cli 7acc3775 @npmcli/map-workspaces/lib/index.js minimatch
    // steps can exceed one byte, even for a one-character interval.
    #[test]
    fn workspace_ranges_support_large_steps() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let names = ["p1", "p2", "p3", "p301", "p601", "pa", "pb"];
        let mut lock = workspace_fixture(root, &names);
        for (pattern, expected) in [
            ("p{1..601..300}", vec!["p1", "p301", "p601"]),
            ("p{3..1..-300}", vec!["p3"]),
            ("p{a..b..300}", vec!["pa"]),
            ("p{3..1..0}", vec!["p1", "p2", "p3"]),
            ("p{a..b..-0}", vec!["pa", "pb"]),
        ] {
            lock["packages"][""]["workspaces"] = json!([pattern]);
            let disk = map_workspaces(&lock["packages"][""], root, &[]).unwrap();
            let cached = map_virtual(&lock, root).unwrap();
            for result in [disk, cached] {
                assert_eq!(result.into_keys().collect::<Vec<_>>(), expected);
            }
        }
    }

    // npm/cli 7acc3775 brace-expansion expandSequence, used by glob
    // and minimatch in @npmcli/map-workspaces/lib/index.js.
    #[test]
    fn mixed_case_sequences_include_punctuation_and_the_empty_choice() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let names = ["xZ", "xa", "x[", "x]", "x", "x^", "x_", "x`", "xB"];
        let mut lock = workspace_fixture(root, &names);
        for (pattern, expected) in [
            ("x{Z..a}", &names[..8]),
            ("x{a..Z..2}", &["xa", "x[", "x]", "x_"][..]),
            ("x{Z..a..3}", &["xZ", "x]", "x`"][..]),
        ] {
            lock["packages"][""]["workspaces"] = json!([pattern]);
            let disk = map_workspaces(&lock["packages"][""], root, &[]).unwrap();
            let cached = map_virtual(&lock, root).unwrap();
            for result in [disk, cached] {
                assert_eq!(result.len(), expected.len(), "{pattern}");
                for name in expected {
                    assert!(result.contains_key(*name), "{pattern} {name}");
                }
            }
        }
    }

    // npm/cli 7acc3775 @npmcli/map-workspaces/lib/index.js glob and
    // minimatch combine independent sequences in the same path component.
    #[test]
    fn adjacent_ranges_and_alternatives_keep_workspace_order() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let names = ["a1", "a2", "a3", "b1", "b2", "c1", "c2", "a10", "b10"];
        let mut lock = workspace_fixture(root, &names);
        for (patterns, expected) in [
            (json!(["{a..b}{1..2}"]), vec!["a1", "a2", "b1", "b2"]),
            (json!(["{a,b}{1..2}", "!b{2..3}"]), vec!["a1", "a2", "b1"]),
            (json!(["{a..b}{9..10}"]), vec!["a10", "b10"]),
        ] {
            lock["packages"][""]["workspaces"] = patterns;
            let disk = map_workspaces(&lock["packages"][""], root, &[]).unwrap();
            let cached = map_virtual(&lock, root).unwrap();
            for result in [disk, cached] {
                assert_eq!(result.into_keys().collect::<Vec<_>>(), expected);
            }
        }
        assert!(super::brace_range("{0..99}{0..99}").is_none());
    }

    // npm/cli 7acc3775 @npmcli/map-workspaces/lib/index.js virtual
    // applies minimatch to the package key, including literal braces.
    #[test]
    fn non_expanding_braces_match_only_the_literal_workspace() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let names = ["pkg{}", "pkg{a}", "pkg{a", "pkga}", "pkg", "pkga"];
        let mut lock = workspace_fixture(root, &names);
        for name in names {
            lock["packages"][""]["workspaces"] = json!([name]);
            let disk = map_workspaces(&lock["packages"][""], root, &[]).unwrap();
            let cached = map_virtual(&lock, root).unwrap();
            for result in [disk, cached] {
                assert_eq!(result.into_keys().collect::<Vec<_>>(), [name]);
            }
        }
    }

    // npm/cli 7acc3775 @npmcli/map-workspaces/lib/index.js: glob and
    // minimatch preserve singleton braces next to other alternatives.
    #[test]
    fn singleton_braces_stay_literal_beside_alternatives() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let names = ["pkg{a}1", "pkg{a}2", "pkga1", "pkga2"];
        let mut lock = workspace_fixture(root, &names);
        for pattern in ["pkg{a}{1,2}", "{pkg,one}{a}[12]", "pkg{a}[12]"] {
            lock["packages"][""]["workspaces"] = json!([pattern]);
            let disk = map_workspaces(&lock["packages"][""], root, &[]).unwrap();
            let cached = map_virtual(&lock, root).unwrap();
            for result in [disk, cached] {
                assert_eq!(
                    result.into_keys().collect::<Vec<_>>(),
                    ["pkg{a}1", "pkg{a}2"]
                );
            }
        }
    }

    // npm/cli 7acc3775 brace-expansion/dist/commonjs/index.js expand_:
    // a non-expanding group leaves later sequences literal.
    #[test]
    fn singleton_brace_position_controls_later_workspace_ranges() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let names = [
            "pkg{a}{1..2}",
            "pkg{a}1",
            "pkg{a}2",
            "pkg1{a}",
            "pkg2{a}",
            "pkg1{tag}{3..4}",
            "pkg2{tag}{3..4}",
        ];
        let mut lock = workspace_fixture(root, &names);
        for (pattern, expected) in [
            ("pkg{a}{1..2}", &names[..1]),
            ("pkg{1..2}{a}", &names[3..5]),
            ("pkg{1..2}{tag}{3..4}", &names[5..]),
        ] {
            lock["packages"][""]["workspaces"] = json!([pattern]);
            let disk = map_workspaces(&lock["packages"][""], root, &[]).unwrap();
            let cached = map_virtual(&lock, root).unwrap();
            for result in [disk, cached] {
                assert_eq!(result.into_keys().collect::<Vec<_>>(), expected);
            }
        }
    }

    // npm/cli 7acc3775 @npmcli/map-workspaces/lib/index.js uses
    // minimatch for classes and braces beside one-of and optional groups.
    #[test]
    fn workspace_classes_and_extglobs_share_a_segment() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let names = ["p1", "p1a", "p1b", "p2", "p2a", "p2b", "pa1", "pb2"];
        let mut lock = workspace_fixture(root, &names);
        for (rule, expected) in [
            ("p[12]@(a|b)", vec!["p1a", "p1b", "p2a", "p2b"]),
            ("p[12]?(a)", vec!["p1", "p1a", "p2", "p2a"]),
            ("p@(a|b)[12]", vec!["pa1", "pb2"]),
            ("p{1..2}@(a|b)", vec!["p1a", "p1b", "p2a", "p2b"]),
            ("p{1,2}?(a)", vec!["p1", "p1a", "p2", "p2a"]),
            ("p@(a|b){1,2}", vec!["pa1", "pb2"]),
            ("p@([12]a|1b)", vec!["p1a", "p1b", "p2a"]),
            ("p@([12]b|a1)", vec!["p1b", "p2b", "pa1"]),
            ("p?([12])", vec!["p1", "p2"]),
            ("p@([ab]1|b2)", vec!["pa1", "pb2"]),
        ] {
            lock["packages"][""]["workspaces"] = json!([rule]);
            let disk = map_workspaces(&lock["packages"][""], root, &[]).unwrap();
            let cached = map_virtual(&lock, root).unwrap();
            for result in [disk, cached] {
                assert_eq!(result.into_keys().collect::<Vec<_>>(), expected);
            }
        }
    }

    // npm/cli 7acc3775 minimatch braceExpand runs before class matching.
    // Disk paths are sorted, while virtual paths retain the lock order.
    #[test]
    fn workspace_sequences_after_character_classes_preserve_order() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let names = ["p1a", "p2a", "p1b", "p2b", "p3a", "p1a..b"];
        let mut lock = workspace_fixture(root, &names);
        for rule in ["p[12]{a..b}", "p[!3]{a..b}", "p[1-2]{b..a}"] {
            lock["packages"][""]["workspaces"] = json!([rule]);
            let disk = map_workspaces(&lock["packages"][""], root, &[]).unwrap();
            let cached = map_virtual(&lock, root).unwrap();
            let paths = disk.into_keys().collect::<Vec<_>>();
            assert_eq!(paths, ["p1a", "p1b", "p2a", "p2b"]);
            let keys = cached.into_keys().collect::<Vec<_>>();
            assert_eq!(keys, ["p1a", "p2a", "p1b", "p2b"]);
        }
    }

    // npm/cli 7acc3775 brace-expansion preserves dollar-prefixed
    // groups in both glob and minimatch without consuming later ranges.
    #[test]
    fn dollar_prefixed_workspace_groups_are_literal() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let names = ["${1..2}", "${a,b}", "${v}1", "${v}2", "$1", "$2", "$a"];
        let mut lock = workspace_fixture(root, &names);
        for (rule, expected) in [
            ("${1..2}", vec!["${1..2}"]),
            ("${a,b}", vec!["${a,b}"]),
            ("${v}{1..2}", vec!["${v}1", "${v}2"]),
        ] {
            lock["packages"][""]["workspaces"] = json!([rule]);
            let disk = map_workspaces(&lock["packages"][""], root, &[]).unwrap();
            let cached = map_virtual(&lock, root).unwrap();
            for result in [disk, cached] {
                assert_eq!(result.into_keys().collect::<Vec<_>>(), expected);
            }
        }
    }

    // npm/cli 7acc3775 minimatch parseClass drops reversed ranges.
    #[test]
    fn descending_workspace_ranges_keep_other_class_members() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let mut lock = workspace_fixture(root, &["pkg-a", "pkg-b", "pkg-z"]);
        for (patterns, expected) in [
            (json!(["pkg-[z-a]"]), vec![]),
            (json!(["pkg-[!z-a]"]), vec![]),
            (json!(["pkg-[z-ab]"]), vec!["pkg-b"]),
            (json!(["pkg-*", "!pkg-[bz-a]"]), vec!["pkg-a", "pkg-z"]),
        ] {
            lock["packages"][""]["workspaces"] = patterns;
            let disk = map_workspaces(&lock["packages"][""], root, &[]).unwrap();
            let cached = map_virtual(&lock, root).unwrap();
            for result in [disk, cached] {
                let mut keys = result.into_keys().collect::<Vec<_>>();
                keys.sort_unstable();
                assert_eq!(keys, expected);
            }
        }
    }

    // npm/cli 7acc3775 minimatch braceExpand leaves unmatched braces
    // literal. Commas and complete classes still have their usual meaning.
    #[test]
    fn unmatched_workspace_braces_keep_neighboring_globs_active() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let names = ["p{a", "p{b", "p{a,x", "p}b,x", "pa"];
        let mut lock = workspace_fixture(root, &names);
        for (patterns, expected) in [
            (json!(["p{[ab]"]), vec!["p{a", "p{b"]),
            (json!(["p{*,x"]), vec!["p{a,x"]),
            (json!(["p}[ab],x"]), vec!["p}b,x"]),
            (json!(["p{*", "!p{*,x"]), vec!["p{a", "p{b"]),
        ] {
            lock["packages"][""]["workspaces"] = patterns;
            let disk = map_workspaces(&lock["packages"][""], root, &[]).unwrap();
            let cached = map_virtual(&lock, root).unwrap();
            for result in [disk, cached] {
                let mut keys = result.into_keys().collect::<Vec<_>>();
                keys.sort_unstable();
                assert_eq!(keys, expected);
            }
        }
    }

    // npm/cli 7acc3775 minimatch parseClass returns no class for an
    // unmatched opening bracket. The following wildcard stays active.
    #[test]
    fn unclosed_workspace_classes_match_a_literal_bracket() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let mut lock = workspace_fixture(root, &["tmp[0", "tmp[0a", "tmp0"]);
        for (patterns, expected) in [
            (json!(["tmp[0"]), vec!["tmp[0"]),
            (json!(["tmp[0*"]), vec!["tmp[0", "tmp[0a"]),
            (json!(["tmp*", "!tmp[0*"]), vec!["tmp0"]),
        ] {
            lock["packages"][""]["workspaces"] = patterns;
            let disk = map_workspaces(&lock["packages"][""], root, &[]).unwrap();
            let cached = map_virtual(&lock, root).unwrap();
            for result in [disk, cached] {
                let mut keys = result.into_keys().collect::<Vec<_>>();
                keys.sort_unstable();
                assert_eq!(keys, expected);
            }
        }
    }

    // npm/cli 7acc3775 brace-expansion's isNumericSequence and
    // isAlphaSequence checks apply to both disk and lockfile matches.
    #[test]
    fn malformed_ranges_keep_the_braces_in_workspace_names() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        for range in ["1..x", "1...3", "one..two", "1..3..x"] {
            let literal = format!("pkg{{{range}}}");
            let sibling = format!("pkg{range}");
            let mut lock = workspace_fixture(root, &[&literal, &sibling]);
            lock["packages"][""]["workspaces"] = json!([literal]);
            let disk = map_workspaces(&lock["packages"][""], root, &[]).unwrap();
            let cached = map_virtual(&lock, root).unwrap();
            for result in [disk, cached] {
                assert_eq!(result.len(), 1);
                assert_eq!(result[&literal], root.join(&literal));
            }
        }
    }

    // npm/cli 7acc3775 @npmcli/map-workspaces/lib/index.js applies
    // minimatch's leading-dot rule after brace expansion.
    #[test]
    fn empty_alternatives_can_expose_an_explicit_dot() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let mut lock = workspace_fixture(root, &[".tools", "a.tools", "b.tools"]);
        for pattern in ["{,a}.tools", "{a,}.tools", "?(a).tools", "*.tools"] {
            let expected = if pattern == "*.tools" {
                ["a.tools", "b.tools"]
            } else {
                [".tools", "a.tools"]
            };
            lock["packages"][""]["workspaces"] = json!([pattern]);
            let disk = map_workspaces(&lock["packages"][""], root, &[]).unwrap();
            let cached = map_virtual(&lock, root).unwrap();
            for result in [disk, cached] {
                let names = result.into_keys().collect::<Vec<_>>();
                assert_eq!(names, expected, "{pattern}");
            }
        }
    }

    // npm/cli 7acc3775 @npmcli/map-workspaces.virtual uses minimatch
    // slashSplit on both package keys and patterns, including exclusions.
    #[test]
    fn virtual_keys_collapse_internal_slashes_only_for_matching() {
        let mut lock = json!({"packages":{
            "":{},
            "pkg//a":{"name":"a"},
            "pkg///b":{"name":"b"},
            "pkg////c":{"name":"c"},
            "pkg/hidden//.d":{"name":"d"},
            "pkg///node_modules/x":{"name":"x"}
        }});
        for (patterns, expected) in [
            (json!(["pkg/*"]), vec!["a", "b", "c"]),
            (json!(["pkg/*", "!pkg/b"]), vec!["a", "c"]),
            (json!(["pkg/*", "!pkg///b"]), vec!["a", "c"]),
            (json!(["pkg/hidden/.d"]), vec!["d"]),
            (json!(["pkg/**"]), vec!["a", "b", "c"]),
        ] {
            lock["packages"][""]["workspaces"] = patterns;
            let result = map_virtual(&lock, Path::new(".")).unwrap();
            assert_eq!(result.into_keys().collect::<Vec<_>>(), expected);
        }
    }

    // npm/cli 7acc3775 @npmcli/map-workspaces/lib/index.js virtual
    // matches each positive pattern against Object.keys(packages).
    #[test]
    fn virtual_entries_enumerate_numeric_keys_within_each_pattern() {
        let mut lock = json!({"packages":{
            "":{"workspaces":["*"]},
            "z":{"name":"z"},
            "10":{"name":"ten"},
            "02":{"name":"padded"},
            "2":{"name":"two"},
            "4294967295":{"name":"limit"},
            "4294967294":{"name":"last"}
        }});
        let names = |lock: &Value| {
            let workspaces = map_virtual(lock, Path::new(".")).unwrap();
            workspaces.into_keys().collect::<Vec<_>>()
        };
        let expected = ["two", "ten", "last", "z", "padded", "limit"];
        assert_eq!(names(&lock), expected);
        lock["packages"][""]["workspaces"] = json!(["z", "*"]);
        let expected = ["z", "two", "ten", "last", "padded", "limit"];
        assert_eq!(names(&lock), expected);
    }

    // npm/cli 7acc3775 @npmcli/map-workspaces/lib/index.js virtual
    // removes ignored keys once and preserves each positive pattern's order.
    #[test]
    fn virtual_exclusions_and_overlapping_patterns_read_the_lock_once() {
        let root = json!({"workspaces":["pkgs/*","*","pkgs/a","!pkgs/z","!drop"]});
        let packages = json!({
            "pkgs/b":{"name":"b"}, "drop":{}, "pkgs/a":{"name":"a"}, "pkgs/z":{},
            "z":{}, "10":{"name":"ten"}, "2":{"name":"two"}, "node_modules/example":{}
        });
        let packages = packages.as_object().unwrap();
        let mut count = 0;
        let records = packages.iter().map(|(key, value)| {
            count += 1;
            (key.as_str(), value)
        });
        let result = map_virtual_entries(&root, records, Path::new(".")).unwrap();
        assert_eq!(count, packages.len());
        let names: Vec<_> = result.into_keys().collect();
        assert_eq!(names, ["b", "a", "two", "ten", "z"]);
    }

    // npm/cli 7acc3775 @npmcli/map-workspaces/lib/index.js skips
    // missing members but propagates read-package.js directory errors.
    #[test]
    fn directory_manifest_preserves_the_workspace_read_error() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::create_dir(root.join("w")).unwrap();
        let pkg = json!({"workspaces":["w"]});
        assert!(map_workspaces(&pkg, root, &[]).unwrap().is_empty());

        fs::create_dir(root.join("w/package.json")).unwrap();
        let err = map_workspaces(&pkg, root, &[]).unwrap_err();
        assert_eq!(err.code, "EISDIR");
        assert_eq!(
            format!("{}: {err}", err.code),
            modpkg_package_json::MANIFEST_IS_DIRECTORY
        );
    }

    // npm/cli 7acc3775 node_modules/@npmcli/map-workspaces/lib/index.js
    // propagates non-ENOENT, non-ENOTDIR normalization failures.
    #[test]
    fn workspace_bin_declarations_are_validated_during_discovery() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::create_dir(root.join("w")).unwrap();
        let file = root.join("w/package.json");
        let pkg = json!({"workspaces":["w"]});
        fs::write(&file, r#"{"bin":[1]}"#).unwrap();
        let err = map_workspaces(&pkg, root, &[]).unwrap_err();
        assert_eq!(err.code, "ERR_INVALID_ARG_TYPE");
        fs::write(&file, r#"{"directories":{"bin":true}}"#).unwrap();
        let err = map_workspaces(&pkg, root, &[]).unwrap_err();
        assert_eq!(err.to_string(), "ref.replace is not a function");
        fs::write(&file, r#"{"name":"ok","bin":["bin/tool"]}"#).unwrap();
        let members = map_workspaces(&pkg, root, &[]).unwrap();
        assert_eq!(members["ok"], root.join("w"));
    }

    // npm/cli 7acc3775 @npmcli/package-json/lib/read-package.js and
    // normalize.js run before map-workspaces can infer a folder name.
    #[test]
    fn workspace_discovery_propagates_parse_and_id_errors() {
        let file = Path::new("w/package.json");
        let err = workspace_manifest(file, b"\xef\xbb\xbf").unwrap_err();
        assert_eq!(err.code, "EJSONPARSE");
        assert_eq!(
            err.message,
            "Invalid package.json: JSONParseError: Unexpected end of JSON input while parsing empty string"
        );
        for bytes in [
            r#"{"name":{"toString":1}}"#,
            r#"{"version":[{"toString":false}],"bin":[1]}"#,
        ] {
            let err = workspace_manifest(file, bytes.as_bytes()).unwrap_err();
            assert_eq!(err.message, "Cannot convert object to primitive value");
        }
    }

    // npm/cli 7acc3775 @npmcli/map-workspaces calls pkgJson.normalize,
    // whose lib/read-package.js decodes UTF-8 before validating the JSON.
    #[test]
    fn workspace_manifest_decodes_invalid_utf8_before_json_parsing() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::create_dir(root.join("w")).unwrap();
        let manifest = root.join("w/package.json");
        let pkg = json!({"workspaces":["w"]});
        let bytes = b"\xef\xbb\xbf{\"name\":\"workspace\",\"description\":\"\xff\"}";
        fs::write(&manifest, bytes).unwrap();
        let result = map_workspaces(&pkg, root, &[]).unwrap();
        assert_eq!(result["workspace"], root.join("w"));
        fs::write(manifest, b"{\xff}").unwrap();
        let error = map_workspaces(&pkg, root, &[]).unwrap_err();
        assert_eq!(error.code, "EJSONPARSE");
    }

    // npm/cli 7acc3775 @npmcli/package-json/lib/normalize.js, missing
    // content and the bundleDependencies property check during discovery.
    #[test]
    fn primitive_workspace_manifests_do_not_create_folder_named_packages() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::create_dir(root.join("w")).unwrap();
        let manifest = root.join("w/package.json");
        let pkg = json!({"workspaces":["w"]});
        for value in ["null", "false", "true", "0", "3", r#""abc""#] {
            fs::write(&manifest, value).unwrap();
            assert!(map_workspaces(&pkg, root, &[]).is_err(), "{value}");
        }
        for value in ["{}", "[]"] {
            fs::write(&manifest, value).unwrap();
            let result = map_workspaces(&pkg, root, &[]).unwrap();
            assert_eq!(result["w"], root.join("w"));
        }
    }

    // npm/cli 7acc3775 @npmcli/map-workspaces/lib/index.js passes the
    // complete component to glob and minimatch, including exclusions.
    #[test]
    fn multiple_extglobs_match_independent_parts_of_a_workspace_name() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let names = [
            "lib-api-dev",
            "other-api",
            "pkg-api",
            "pkg-web",
            "pkg-web-dev",
            "site-app",
            "site-web",
        ];
        let mut lock = workspace_fixture(root, &names);
        for (patterns, expected) in [
            (
                json!(["@(pkg|site)-@(api|web)"]),
                vec!["pkg-api", "pkg-web", "site-web"],
            ),
            (
                json!(["@(pkg|site)-web?(-dev)"]),
                vec!["pkg-web", "pkg-web-dev", "site-web"],
            ),
            (
                json!(["@(pkg|lib)-@(web|api)?(-dev)"]),
                vec!["lib-api-dev", "pkg-api", "pkg-web", "pkg-web-dev"],
            ),
            (
                json!(["*", "!@(pkg|site)-@(web|api)?(-dev)"]),
                vec!["lib-api-dev", "other-api", "site-app"],
            ),
        ] {
            lock["packages"][""]["workspaces"] = patterns;
            let disk = map_workspaces(&lock["packages"][""], root, &[]).unwrap();
            let cached = map_virtual(&lock, root).unwrap();
            for result in [disk, cached] {
                assert_eq!(result.into_keys().collect::<Vec<_>>(), expected);
            }
        }
    }

    // npm/cli 7acc3775 @npmcli/map-workspaces/lib/index.js uses glob
    // and minimatch for scoped directories and Unicode literal prefixes.
    #[test]
    fn workspace_extglobs_preserve_scope_and_unicode_prefixes() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let mut lock = json!({"packages":{"":{}}});
        for (scope, name) in [
            ("@core", "a"),
            ("@tools", "b"),
            ("@demo", "c"),
            ("core", "d"),
            ("自治-core", "e"),
            ("自治-tools", "f"),
        ] {
            let key = format!("packages/{scope}/{name}");
            let dir = root.join(&key);
            fs::create_dir_all(&dir).unwrap();
            let pkg = json!({"name":name});
            fs::write(dir.join("package.json"), pkg.to_string()).unwrap();
            lock["packages"][key] = pkg;
        }
        let scoped = "packages/@@(core|tools)/*";
        for (patterns, expected) in [
            (json!([scoped]), vec!["a", "b"]),
            (json!([scoped, "!packages/@tools/*"]), vec!["a"]),
            (json!(["packages/自治-@(core|tools)/*"]), vec!["e", "f"]),
        ] {
            lock["packages"][""]["workspaces"] = patterns;
            let disk = map_workspaces(&lock["packages"][""], root, &[]).unwrap();
            let cached = map_virtual(&lock, root).unwrap();
            for result in [disk, cached] {
                assert_eq!(result.into_keys().collect::<Vec<_>>(), expected);
            }
        }
    }

    // npm/cli 7acc3775 @npmcli/map-workspaces/lib/index.js: both glob
    // and minimatch count UTF-16 units in ordinary wildcard patterns.
    #[test]
    fn workspace_wildcards_count_utf16_units() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let names = ["pkg-α", "pkg-漢", "pkg-𐐨", "漢α字", "漢𐐨字"];
        let mut lock = workspace_fixture(root, &names);
        for (patterns, expected) in [
            (json!(["pkg-?"]), vec!["pkg-α", "pkg-漢"]),
            (json!(["pkg-??"]), vec!["pkg-𐐨"]),
            (json!(["pkg-[!z]?"]), vec!["pkg-𐐨"]),
            (json!(["pkg-*", "!pkg-??"]), vec!["pkg-α", "pkg-漢"]),
            (json!(["pkg-???"]), vec![]),
            (json!(["漢?字"]), vec!["漢α字"]),
            (json!(["漢??字"]), vec!["漢𐐨字"]),
            (json!(["漢[!z]字"]), vec!["漢α字"]),
            // npm/cli 7acc3775 minimatch brace-expressions.js uses Unicode Cc.
            (json!(["pkg?[[:cntrl:]]"]), vec![]),
            (json!(["pkg?[![:cntrl:]]?"]), vec![]),
            (
                json!(["pkg?[![:cntrl:]]"]),
                vec!["pkg-α", "pkg-漢", "pkg-𐐨"],
            ),
        ] {
            lock["packages"][""]["workspaces"] = patterns;
            let disk = map_workspaces(&lock["packages"][""], root, &[]).unwrap();
            let cached = map_virtual(&lock, root).unwrap();
            for result in [disk, cached] {
                let mut keys = result.into_keys().collect::<Vec<_>>();
                keys.sort_unstable();
                assert_eq!(keys, expected);
            }
        }
    }

    // npm/cli 7acc3775 minimatch/dist/commonjs/brace-expressions.js:
    // alpha includes letter numbers, digit includes only Nd, and the
    // Unicode flag applies even to a preceding question mark.
    #[test]
    fn unicode_workspace_classes_use_scalar_categories_per_component() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let names = ["p/a漢", "p/bⅧ", "p/c𐐨", "p/dΔ", "p/e²", "p/𐐨２"];
        let mut lock = workspace_fixture(root, &names);
        for (pattern, indices) in [
            ("p/?[[:alpha:]]", vec![0, 1, 2, 3]),
            ("p/?[![:alpha:]]", vec![4, 5]),
            ("p/?[[:alnum:]]", vec![0, 1, 2, 3, 5]),
            ("p/?[[:digit:]]", vec![5]),
            ("p/?[[:lower:]]", vec![2]),
            ("p/?[[:upper:]]", vec![3]),
        ] {
            lock["packages"][""]["workspaces"] = json!([pattern]);
            let disk = map_workspaces(&lock["packages"][""], root, &[]).unwrap();
            let cached = map_virtual(&lock, root).unwrap();
            assert_eq!(disk, cached, "{pattern}");
            let expected: Vec<_> = indices.into_iter().map(|i| names[i]).collect();
            assert_eq!(cached.into_keys().collect::<Vec<_>>(), expected, "{pattern}");
        }
        let blank = compile("a[[:blank:]]b").unwrap();
        let space = compile("a[[:space:]]b").unwrap();
        assert!(glob_match(&blank, "a\u{3000}b"));
        assert!(!glob_match(&blank, "a\u{2028}b"));
        assert!(glob_match(&space, "a\u{2028}b"));
    }

    // npm/cli 7acc3775 minimatch combines adjacent Unicode classes in
    // a single /u expression, including negative classes and wildcards.
    #[test]
    fn repeated_classes_preserve_literal_stems_and_scalar_widths() {
        let digits = compile("release-[[:digit:]][[:digit:]]").unwrap();
        assert!(glob_match(&digits, "release-２٣"));
        assert!(!glob_match(&digits, "release-２²"));
        let prefix = compile("release-[![:digit:]]?[[:digit:]]").unwrap();
        assert!(glob_match(&prefix, "release-漢𐐨２"));
        assert!(!glob_match(&prefix, "release-２𐐨２"));
        let letters = compile("lib-[[:alpha:]]*[[:alpha:]].js").unwrap();
        assert!(glob_match(&letters, "lib-α2漢.js"));
        assert!(!glob_match(&letters, "lib-α2漢.ts"));
    }

    // npm-packlist uses globSync's native nocase default for files.
    // Both modes must compare the filename surrounding a Unicode class.
    #[test]
    fn class_projection_leaves_literal_case_to_the_matcher() {
        let pattern = "Pkg-[[:alpha:]].JS";
        for nocase in [false, true] {
            let matcher = compile_glob(pattern, true, nocase).unwrap();
            assert!(glob_match(&matcher, "Pkg-漢.JS"));
            assert_eq!(glob_match(&matcher, "pkg-漢.js"), nocase);
            assert!(!glob_match(&matcher, "app-漢.js"));
            assert!(!glob_match(&matcher, "Pkg-漢.TS"));
        }
    }

    // npm/cli 7acc3775 minimatch brace-expressions.js uses P for
    // punctuation and excludes Z and C for graphical characters.
    #[test]
    fn posix_punctuation_and_graphical_symbols_are_distinct() {
        let punct = compile("pkg-[[:punct:]]").unwrap();
        let graph = compile("pkg-[[:graph:]]").unwrap();
        for (name, punctuation, graphical) in [
            ("pkg-。", true, true),
            ("pkg-_", true, true),
            ("pkg-+", false, true),
            ("pkg-🐱", false, true),
            ("pkg-\u{a0}", false, false),
            ("pkg-\u{200b}", false, false),
        ] {
            assert_eq!(glob_match(&punct, name), punctuation, "{name}");
            assert_eq!(glob_match(&graph, name), graphical, "{name}");
        }
    }

    // npm/cli 7acc3775 @npmcli/map-workspaces/lib/index.js uses glob
    // and minimatch on separate components of a multi-level path.
    #[test]
    fn literal_directories_do_not_change_neighboring_wildcard_widths() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let names = ["p/a/漢/α", "p/a/漢/𐐨", "p/b/字/界"];
        let mut lock = workspace_fixture(root, &names);
        for (pattern, expected) in [
            ("p/*/漢/?", vec![names[0]]),
            ("p/*/漢/??", vec![names[1]]),
            ("p/*/漢/???", vec![]),
            ("p/*/漢/[!a-z]", vec![names[0]]),
            ("**/漢/?", vec![names[0]]),
            ("p/**/漢/??", vec![names[1]]),
            ("p/a/**/漢/??", vec![names[1]]),
            ("p/**/漢/???", vec![]),
            ("p/*/*/[![:cntrl:]]?", vec![]),
            ("p/*/*/[[:cntrl:]]", vec![]),
        ] {
            lock["packages"][""]["workspaces"] = json!([pattern]);
            let disk = map_workspaces(&lock["packages"][""], root, &[]).unwrap();
            let cached = map_virtual(&lock, root).unwrap();
            for result in [disk, cached] {
                assert_eq!(result.into_keys().collect::<Vec<_>>(), expected);
            }
        }
    }

    // npm/cli 7acc3775 mapWorkspaces.virtual selects lock keys via minimatch.
    #[test]
    fn one_of_workspaces_keep_literal_prefixes_and_suffixes() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let mut lock = json!({"packages":{"":{}}});
        for name in [
            "app-api",
            "app-web",
            "lib-web",
            ".app-web",
            "app",
            "api-web",
            "app-web/sub",
        ] {
            let key = format!("packages/{name}");
            let dir = root.join(&key);
            fs::create_dir_all(&dir).unwrap();
            let pkg = json!({"name":name.replace('/', "-")});
            fs::write(dir.join("package.json"), pkg.to_string()).unwrap();
            lock["packages"][key] = pkg;
        }
        for (pattern, expected) in [
            ("packages/@(app|lib)-web", ["app-web", "lib-web"]),
            ("packages/app-@(web|api)", ["app-api", "app-web"]),
            ("packages/*p-@(web|api)", ["app-api", "app-web"]),
            ("packages/app-@(a|w)*", ["app-api", "app-web"]),
            ("packages/app-@(a|w)??", ["app-api", "app-web"]),
        ] {
            lock["packages"][""]["workspaces"] = json!([pattern]);
            let disk = map_workspaces(&lock["packages"][""], root, &[]).unwrap();
            let cached = map_virtual(&lock, root).unwrap();
            for result in [disk, cached] {
                let names = result.into_keys().collect::<Vec<_>>();
                assert_eq!(names, expected, "{pattern}");
            }
        }
    }

    // npm/cli 7acc3775 @npmcli/map-workspaces/lib/index.js uses
    // minimatch defaults for both ordering and virtual package keys.
    #[test]
    fn leading_hash_is_a_comment_unless_quoted_by_a_class() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let mut lock = workspace_fixture(root, &["#dev", "b"]);
        let pkg = json!({"name":"dev"});
        fs::write(root.join("#dev/package.json"), pkg.to_string()).unwrap();
        lock["packages"]["#dev"] = pkg;
        for (patterns, expected) in [
            (json!(["#dev", "b"]), vec!["b"]),
            (json!(["#dev", "b", "[#]dev"]), vec!["b", "dev"]),
            (json!(["[#]dev", "b"]), vec!["dev", "b"]),
        ] {
            lock["packages"][""]["workspaces"] = patterns;
            let disk = map_workspaces(&lock["packages"][""], root, &[]).unwrap();
            let cached = map_virtual(&lock, root).unwrap();
            for result in [disk, cached] {
                assert_eq!(result.into_keys().collect::<Vec<_>>(), expected);
            }
        }
    }

    // npm/cli 7acc3775 map-workspaces.virtual keeps the empty package
    // key. appendNegatedPatterns strips a leading slash or "./" before
    // minimatch tests an empty pattern against that exact key.
    #[test]
    fn empty_virtual_patterns_match_only_the_lockfile_root() {
        let mut lock = json!({"packages":{"":{"name":"root"},"a":{"name":"a"}}});
        for (patterns, expected) in [
            (json!([""]), vec!["root"]),
            (json!(["./"]), vec!["root"]),
            (json!(["missing/.."]), vec!["root"]),
            (json!(["/", "*"]), vec!["root", "a"]),
            (json!(["**", "!./"]), vec!["a"]),
            (json!(["*"]), vec!["a"]),
        ] {
            lock["packages"][""]["workspaces"] = patterns;
            let result = map_virtual(&lock, Path::new("repo")).unwrap();
            assert_eq!(result.into_keys().collect::<Vec<_>>(), expected);
        }
    }

    // npm/map-workspaces 5efc5e30 uses minimatch with the default
    // optimization level for both disk ordering and virtual matching.
    #[test]
    fn parent_segments_cancel_before_workspace_discovery() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let mut lock = workspace_fixture(root, &["pkga", "pkgb", "lib"]);
        for (patterns, expected) in [
            (json!(["missing/../pkga"]), "pkga"),
            (json!(["other/a/../../lib"]), "lib"),
            (json!(["*/../pkgb"]), "pkgb"),
            (json!(["pkg*", "!missing/../pkgb"]), "pkga"),
        ] {
            lock["packages"][""]["workspaces"] = patterns;
            let disk = map_workspaces(&lock["packages"][""], root, &[]).unwrap();
            let cached = map_virtual(&lock, root).unwrap();
            for result in [disk, cached] {
                assert_eq!(result.into_keys().collect::<Vec<_>>(), [expected]);
            }
        }
    }

    // npm/map-workspaces 5efc5e30 uses minimatch(partial:true) only
    // to order discovered directories. Lockfile paths match in full.
    #[test]
    fn earlier_partial_matches_order_disk_workspaces_without_adding_directories() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let mut lock = workspace_fixture(root, &["a", "z", "b"]);
        let deep = root.join("z/deep");
        fs::create_dir(&deep).unwrap();
        let pkg = json!({"name":"z-deep"});
        fs::write(deep.join("package.json"), pkg.to_string()).unwrap();
        lock["packages"]["z/deep"] = pkg;
        for (first, expected, cached) in [
            (
                "z/deep",
                vec!["z", "z-deep", "a", "b"],
                vec!["z-deep", "a", "z", "b"],
            ),
            ("z/absent", vec!["z", "a", "b"], vec!["a", "z", "b"]),
        ] {
            lock["packages"][""]["workspaces"] = json!([first, "*"]);
            let disk = map_workspaces(&lock["packages"][""], root, &[]).unwrap();
            let virtual_map = map_virtual(&lock, root).unwrap();
            assert_eq!(disk.into_keys().collect::<Vec<_>>(), expected);
            assert_eq!(virtual_map.into_keys().collect::<Vec<_>>(), cached);
        }
    }

    // npm/cli 7acc3775 @npmcli/map-workspaces/lib/index.js,
    // addDuplicateErrorMessages follows the first sighting of each name.
    #[test]
    fn duplicate_groups_keep_first_name_order_across_overlapping_patterns() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        for (key, name) in [("a", "x"), ("b", "y"), ("c", "y"), ("d", "x"), ("e", "x")] {
            let dir = root.join(key);
            fs::create_dir(&dir).unwrap();
            fs::write(dir.join("package.json"), json!({"name":name}).to_string()).unwrap();
        }
        let pkg = json!({"workspaces":["*", "a", "c"]});
        let err = map_workspaces(&pkg, root, &[]).unwrap_err();
        assert_eq!(err.code, "EDUPLICATEWORKSPACE");
        let path = |key| format!("    {}", root.join(key).display());
        let expected = [
            "must not have multiple workspaces with the same name".to_owned(),
            "package 'x' has conflicts in the following paths:".to_owned(),
            path("a"),
            path("d"),
            path("e"),
            "package 'y' has conflicts in the following paths:".to_owned(),
            path("b"),
            path("c"),
        ];
        assert_eq!(err.message, expected.join("\n"));
    }

    #[test]
    fn overlapping_patterns_read_each_candidate_once_including_missing_manifests() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        for key in [
            "packages/app",
            "packages/app/deps/leaf",
            "packages/lib",
            "packages/skip",
        ] {
            let dir = root.join(key);
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("package.json"), "{}").unwrap();
        }
        let pkg = json!({"workspaces": [
            "packages/**", "packages/*", "packages/app/**", "packages/**", "!packages/skip/**"
        ]});
        let mut reads = Vec::new();
        let members = map_with_reader(&pkg, root, &[], |path| {
            reads.push(path.strip_prefix(root).unwrap().to_owned());
            fs::read(path)
        })
        .unwrap();
        assert_eq!(
            members.keys().map(String::as_str).collect::<Vec<_>>(),
            ["app", "leaf", "lib"]
        );
        assert_eq!(
            reads,
            [
                "packages",
                "packages/app",
                "packages/app/deps",
                "packages/app/deps/leaf",
                "packages/lib",
            ]
            .map(|key| Path::new(key).join("package.json"))
        );
    }

    // npm/map-workspaces 5efc5e30 directory globs do not need to read
    // inside a matched leaf for a fixed-depth declaration.
    #[test]
    fn finite_workspace_globs_stop_before_nested_source_trees() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let keys = [
            "packages/a",
            "packages/a/deep",
            "packages/a/deep/source",
            "apps/b/test",
            "apps/b/test/more",
        ];
        for key in keys {
            let dir = root.join(key);
            fs::create_dir_all(&dir).unwrap();
            let pkg = json!({"name":key.replace('/', "-")});
            fs::write(dir.join("package.json"), pkg.to_string()).unwrap();
        }
        for (globs, depth, names) in [
            (json!(["packages/*"]), 2, vec![keys[0]]),
            (
                json!(["packages/*", "apps/*/test"]),
                3,
                vec![keys[0], keys[3]],
            ),
            (
                json!(["packages/**", "apps/*/test"]),
                4,
                vec![keys[0], keys[1], keys[2], keys[3]],
            ),
        ] {
            let pkg = json!({"workspaces":globs});
            let patterns = get_patterns(&pkg).unwrap();
            let observed = workspace_entries(root, &patterns)
                .map(|entry| entry.unwrap().depth())
                .max();
            assert_eq!(observed, Some(depth));
            let result = map_workspaces(&pkg, root, &[]).unwrap();
            let expected: Vec<_> = names.iter().map(|name| name.replace('/', "-")).collect();
            assert_eq!(result.into_keys().collect::<Vec<_>>(), expected);
        }
    }

    #[test]
    fn workspace_walk_prunes_only_unreachable_subtrees() {
        // Disk snapshots from npm/map-workspaces 5efc5e30, with package
        // names n0..n12 assigned to these directories in fixture order.
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let keys = [
            ".git",
            ".git/hooks",
            ".git/pkg",
            ".cache/.local",
            "target",
            "target/debug",
            "packages/a",
            "packages/.nested",
            "packages/.nested/test",
            "packages/b",
            "other/.foo",
            "other/not-hidden",
            "target/node_modules/pkg",
        ];
        for (i, key) in keys.iter().enumerate() {
            let path = root.join(key);
            fs::create_dir_all(&path).unwrap();
            let manifest = json!({"name": format!("n{i}")});
            fs::write(path.join("package.json"), manifest.to_string()).unwrap();
        }
        let rows = json!([
            [["**"], ["n11", "n6", "n9", "n4", "n5"]],
            [["**", "!target/**"], ["n11", "n6", "n9"]],
            [["**", "!target"], ["n11", "n6", "n9", "n5"]],
            [["**", ".git/pkg"], ["n11", "n6", "n9", "n4", "n5", "n2"]],
            [["packages/*"], ["n6", "n9"]],
            [["packages/.nested/**"], ["n7", "n8"]],
            [["{.git,packages}/*"], ["n1", "n2", "n6", "n9"]],
            [["**/.nested/**"], ["n7", "n8"]],
        ]);
        for row in rows.as_array().unwrap() {
            let pkg = json!({"workspaces": row[0]});
            let result = map_workspaces(&pkg, root, &[]).unwrap();
            let names = result.into_keys().collect::<Vec<_>>();
            assert_eq!(json!(names), row[1], "{}", row[0]);
        }

        let visited = |globs| {
            let pkg = json!({"workspaces": globs});
            let patterns = get_patterns(&pkg).unwrap();
            workspace_entries(root, &patterns)
                .map(|entry| entry.unwrap().into_path())
                .collect::<IndexSet<_>>()
        };
        let all = visited(json!(["**"]));
        assert!(all.contains(&root.join("target/debug")));
        assert!(!all.contains(&root.join(".git")));
        assert!(!all.contains(&root.join("packages/.nested")));
        assert!(!all.contains(&root.join("target/node_modules")));
        assert!(!visited(json!(["packages/*"])).contains(&root.join("target")));
        assert!(!visited(json!(["**", "!target/**"])).contains(&root.join("target")));
        assert!(visited(json!(["**", "!target"])).contains(&root.join("target/debug")));
        assert!(visited(json!(["**", ".git/pkg"])).contains(&root.join(".git/pkg")));

        // npm/cli 7acc3775 @npmcli/map-workspaces getGlobOpts passes
        // nested exclusions to glob before package.json reads.
        let child = root.join("packages/a/generated");
        fs::create_dir_all(&child).unwrap();
        assert!(visited(json!(["**", "!packages/a"])).contains(&child));
        let pruned = visited(json!(["**", "!packages/a/**"]));
        assert!(!pruned.contains(&child));
        assert!(!pruned.contains(&root.join("packages/a")));
        assert!(pruned.contains(&root.join("packages/b")));
    }

    // npm/cli 7acc3775 minimatch levelOneOptimize keeps reducing after
    // leading parents and globstars. Only compare inventory strings.
    #[test]
    fn unpaired_parents_do_not_disable_later_pattern_reductions() {
        for (source, expected) in [
            ("../tmp/../packages/*", "../packages/*"),
            ("../../tmp/../a", "../../a"),
            ("**/../tmp/../a", "**/../a"),
            ("temp/../../a", "../a"),
        ] {
            assert_eq!(super::fold_parents(source).as_deref(), Some(expected));
        }
        let pattern = super::PathPattern::new("../tmp/../packages/*").unwrap();
        assert!(pattern.is_match("../packages/a"));
        assert!(!pattern.is_match("packages/a"));
        assert!(!pattern.is_match("../../packages/a"));
    }

    // npm/cli 7acc3775 minimatch make() expands braces before
    // levelOneOptimize. Each arm can lose a different component.
    #[test]
    fn brace_alternatives_reduce_parents_independently() {
        let pattern = super::PathPattern::new("{tmp/../src,lib}/*.js").unwrap();
        assert!(pattern.is_match("src/main.js"));
        assert!(pattern.is_match("lib/main.js"));
        assert!(!pattern.is_match("src/.hidden.js"));
        let pattern = super::PathPattern::new("src/{tmp,other}/../a").unwrap();
        assert!(pattern.is_match("src/a"));
        assert!(!pattern.is_match("a"));
    }

    #[test]
    fn inventory_path_patterns_apply_dot_rules_to_each_extglob_arm() {
        let pattern = super::PathPattern::new("packages/@(lib|.tools|*)").unwrap();
        assert!(pattern.is_match("packages/lib"));
        assert!(pattern.is_match("packages/other"));
        assert!(pattern.is_match("packages/.tools"));
        assert!(!pattern.is_match("packages/.skip"));
        assert!(!pattern.is_match("packages/lib/deep"));
        let literal = super::PathPattern::new("packages/{lib").unwrap();
        assert!(literal.is_match("packages/{lib"));
        assert!(!literal.is_match("packages/lib"));
    }

    // npm/map-workspaces 5efc5e30 lib/index.js uses minimatch for
    // negation overrides and virtual entries, and glob on disk.
    #[test]
    fn repeated_separators_preserve_workspace_selection_and_overrides() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let mut lock = json!({"packages":{"":{}}});
        for (key, name) in [("packages/a", "alpha"), ("packages/b", "beta")] {
            let dir = root.join(key);
            fs::create_dir_all(&dir).unwrap();
            let pkg = json!({"name":name});
            fs::write(dir.join("package.json"), pkg.to_string()).unwrap();
            lock["packages"][key] = pkg;
        }
        for (patterns, expected) in [
            (json!(["packages///a"]), vec!["alpha"]),
            (json!(["packages//*", "!packages///b"]), vec!["alpha"]),
            (
                json!(["packages/*", "!packages/b", "packages///b"]),
                vec!["alpha", "beta"],
            ),
            (json!(["packages/./a"]), vec![]),
        ] {
            lock["packages"][""]["workspaces"] = patterns;
            let disk = map_workspaces(&lock["packages"][""], root, &[]).unwrap();
            let cached = map_virtual(&lock, root).unwrap();
            assert_eq!(disk.into_keys().collect::<Vec<_>>(), expected);
            assert_eq!(cached.into_keys().collect::<Vec<_>>(), expected);
        }
        lock["packages"][""]["workspaces"] = json!(["packages//*/"]);
        let disk = map_workspaces(&lock["packages"][""], root, &[]).unwrap();
        assert_eq!(disk.len(), 2);
        assert!(map_virtual(&lock, root).unwrap().is_empty());
    }

    // npm/cli 7acc3775 minimatch, complete repeated arms in inventory paths.
    #[test]
    fn fixed_depth_extglobs_require_whole_repetitions_and_all_components() {
        let pattern = PathPattern::new("x/+(あ)/!(dev|opt)").unwrap();
        for path in ["x/あ/prod", "x/ああ/lib"] {
            assert!(pattern.is_match(path), "{path}");
        }
        for path in ["x/あ", "y/あ/p", "x/あa/l", "x/あ/dev", "x/あ/l/s"] {
            assert!(!pattern.is_match(path), "{path}");
        }
        let pattern = PathPattern::new("x/+(ab)").unwrap();
        assert!(pattern.is_match("x/abab"));
        assert!(!pattern.is_match("x/aba"));
    }

    // npm/cli 7acc3775 workspaces/arborist/lib/query-selector-all.js
    // pathPseudo passes the full resolved selector path to minimatch.
    #[test]
    fn negative_inventory_groups_match_arms_with_the_literal_suffix() {
        for raw in ["x/!(dev|test)-pkg", "x/**/!(dev|test)-pkg"] {
            let pattern = super::PathPattern::new(raw).unwrap();
            for path in ["x/prod-pkg", "x/dev-a-pkg", "x/-pkg", "x/dev-pkg-pkg"] {
                assert!(pattern.is_match(path), "{raw}: {path}");
            }
            for path in ["x/dev-pkg", "x/test-pkg", "x/prod", "x/.dev-pkg"] {
                assert!(!pattern.is_match(path), "{raw}: {path}");
            }
        }
        let pattern = super::PathPattern::new("x/**/!(dev*|test)-pkg").unwrap();
        assert!(pattern.is_match("x/lib/prod-pkg"));
        assert!(!pattern.is_match("x/lib/dev-a-pkg"));
        assert!(!pattern.is_match("x/.hidden/prod-pkg"));
    }

    // npm/cli 7acc3775 minimatch 10.2.5 includes trailing wildcards
    // when checking each negative arm, including under a globstar.
    #[test]
    fn negative_groups_check_the_complete_wildcard_suffix() {
        let pattern = super::PathPattern::new("x/**/!(dev|test).*").unwrap();
        assert!(pattern.is_match("x/foo.js"));
        assert!(pattern.is_match("x/lib/demo.min.js"));
        assert!(!pattern.is_match("x/.js"));
        assert!(!pattern.is_match("x/test.min.js"));
        assert!(!pattern.is_match("x/lib/dev.js"));
        assert!(!pattern.is_match("x/lib/foo"));
        let prefix = super::PathPattern::new("x/pkg-!(dev|test).*").unwrap();
        assert!(prefix.is_match("x/pkg-.js"));
        assert!(!prefix.is_match("x/pkg-dev.min.js"));

        // minimatch 10.2.5 includes the complete extension group
        // in every forbidden arm, including its end-of-segment anchor.
        let js = super::PathPattern::new("x/!(dev|test).@(js|ts)").unwrap();
        assert!(js.is_match("x/dev.min.js"));
        assert!(js.is_match("x/other.ts"));
        assert!(!js.is_match("x/test.js"));
        assert!(!js.is_match("x/dev.ts"));
        assert!(!js.is_match("x/other.txt"));
        assert!(!js.is_match("x/.js"));
    }

    // npm/cli 7acc3775 workspaces/arborist/lib/query-selector-all.js
    // pathPseudo uses minimatch's zero-or-more and one-or-more groups.
    #[test]
    fn inventory_repetition_keeps_a_literal_suffix_after_complete_arms() {
        for op in ['+', '*'] {
            let raw = format!("x/{op}(pre-|ts-)pkg");
            let pattern = super::PathPattern::new(&raw).unwrap();
            assert!(pattern.is_match("x/pre-pkg"));
            assert!(pattern.is_match("x/pre-ts-pkg"));
            assert_eq!(pattern.is_match("x/pkg"), op == '*');
            assert!(!pattern.is_match("x/pre-tpkg"));
        }
        let repeated = super::PathPattern::new("x/**/+(ab)-pkg").unwrap();
        assert!(repeated.is_match("x/ab-pkg"));
        assert!(repeated.is_match("x/lib/abab-pkg"));
        assert!(!repeated.is_match("x/.hidden/ab-pkg"));
        let dotted = super::PathPattern::new("x/*(x).hidden").unwrap();
        assert!(dotted.is_match("x/.hidden"));
        assert!(dotted.is_match("x/x.hidden"));
    }

    // npm/cli 7acc3775 minimatch applied to inventory and diff paths.
    #[test]
    fn inventory_extglobs_preserve_literal_stems_and_only_guard_leading_dots() {
        let repeated = super::PathPattern::new("x/**/pkg-+(a|ab|bc)-cli").unwrap();
        assert!(repeated.is_match("x/pkg-abc-cli"));
        assert!(repeated.is_match("x/lib/pkg-abbc-cli"));
        assert!(!repeated.is_match("x/pkg--cli"));
        assert!(!repeated.is_match("x/.cache/pkg-abc-cli"));
        let optional = super::PathPattern::new("x/pkg-*(ab)-cli").unwrap();
        assert!(optional.is_match("x/pkg--cli"));
        assert!(optional.is_match("x/pkg-abab-cli"));
        assert!(!optional.is_match("x/pkg-abc-cli"));
        let negated = super::PathPattern::new("x/pkg-!(*dev|test)-cli").unwrap();
        assert!(negated.is_match("x/pkg-prod-cli"));
        assert!(negated.is_match("x/pkg-.other-cli"));
        assert!(!negated.is_match("x/pkg-.dev-cli"));
        assert!(!negated.is_match("x/pkg-test-cli"));
        let dotted = super::PathPattern::new("x/.pkg-!(dev|test)-cli").unwrap();
        assert!(dotted.is_match("x/.pkg-prod-cli"));
    }

    #[test]
    fn inventory_extglobs_repeat_complete_arms_and_preserve_globstar_dot_rules() {
        let pattern = super::PathPattern::new("**/+(a|ab|bc)").unwrap();
        for path in ["abc", "modules/ababc", "x/y/abcbc"] {
            assert!(pattern.is_match(path), "{path}");
        }
        for path in ["ac", ".hidden/abc", "x/ab/extra", "x/", "abcb"] {
            assert!(!pattern.is_match(path), "{path}");
        }
        let negative = super::PathPattern::new("x//!(opt|d*)").unwrap();
        assert!(negative.is_match("x/prod"));
        for path in ["x/opt", "x/dev", "x/.hidden", "x/pkg/prod"] {
            assert!(!negative.is_match(path), "{path}");
        }
        let descendants = super::PathPattern::new("+(a|b)/**").unwrap();
        assert!(!descendants.is_match("a"));
        assert!(descendants.is_match("a/x/y"));
        let optional = super::PathPattern::new("x/?(a|bc)").unwrap();
        assert!(optional.is_match("x/bc"));
        assert!(!optional.is_match("x/abc"));
        let dotted = super::PathPattern::new("x/*(.dev|opt)").unwrap();
        assert!(dotted.is_match("x/.devopt"));
        assert!(!dotted.is_match("x/.opt"));
        // Workspace mapping remains independent of query path extensions.
        assert!(!Pattern::new("x/+(a|bc)").unwrap().directory_match("x/abc"));
    }

    #[test]
    fn common_workspace_prefixes_need_no_extra_regexes() {
        for source in ["packages/*", "packages/**", "modules/*/tools/*"] {
            let pattern = Pattern::new(source).unwrap();
            assert!(pattern.parent.is_none());
            assert_eq!(pattern.parts.len(), source.split('/').count());
            assert!(
                pattern
                    .parts
                    .iter()
                    .all(|s| !matches!(s, Segment::Pattern { .. }))
            );
        }
    }
}

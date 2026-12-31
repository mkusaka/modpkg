//! Port of @npmcli/map-workspaces/lib/index.js. See LICENSE.md.
use globset::{GlobBuilder, GlobMatcher};
use icu_collator::Collator;
use indexmap::{IndexMap, IndexSet};
use serde_json::Value;
use std::{
    fmt, fs,
    path::{Path, PathBuf},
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
    GlobBuilder::new(pattern)
        .literal_separator(true)
        .empty_alternates(true)
        .backslash_escape(false)
        .build()
        .map(|g| g.compile_matcher())
        .map_err(|e| error("EWORKSPACESCONFIG", e.to_string()))
}

// A wildcard cannot stand in for a leading dot. Filter each alternative
// independently, so {*,.hidden} cannot also select .cache.
enum Segment {
    Literal(Box<str>),
    Repeated(Box<[Box<str>]>),
    Excluded(Box<[Segment]>),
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
        let mut remaining = source;
        while let Some(body) = remaining.strip_prefix('{')
            && let Some((choices, suffix)) = body.split_once('}')
        {
            let mut nullable = false;
            for choice in choices.split(',') {
                nullable |= choice.is_empty();
                if explicit_dot(choice) {
                    dotted.push(compile(&format!("{choice}{suffix}"))?);
                }
            }
            if !nullable {
                break;
            }
            if explicit_dot(suffix) {
                dotted.push(compile(suffix)?);
                break;
            }
            remaining = suffix;
        }
        Ok(Self::Pattern { matcher, dotted })
    }

    fn globstar(&self) -> bool {
        matches!(self, Self::Globstar)
    }

    fn matches(&self, name: &str) -> bool {
        match self {
            Self::Literal(text) => text.as_ref() == name,
            Self::Excluded(choices) => {
                !name.starts_with('.') && !choices.iter().any(|choice| choice.matches(name))
            }
            Self::Repeated(choices) => {
                // Track all possible word boundaries instead of committing
                // to the first arm or backtracking through overlapping arms.
                let mut reachable = vec![false; name.len() + 1];
                reachable[0] = true;
                for (start, _) in name.char_indices() {
                    if reachable[start] {
                        for choice in choices {
                            if name[start..].starts_with(choice.as_ref()) {
                                reachable[start + choice.len()] = true;
                            }
                        }
                    }
                }
                !name.is_empty() && reachable[name.len()]
            }
            Self::Star | Self::Globstar => !name.starts_with('.'),
            Self::Pattern { matcher, dotted } => {
                if name.starts_with('.') && !explicit_dot(matcher.glob().glob()) {
                    return dotted.iter().any(|p| p.is_match(name));
                }
                matcher.is_match(name)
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
    virtual_root: bool,
    parts: Vec<Segment>,
}

// Nested one-of groups that occupy whole arms are unions, not products.
// Flatten those arms in one pass without enumerating nested combinations.
fn one_of_arms(rest: &str) -> Option<(Vec<&str>, &str)> {
    let bytes = rest.as_bytes();
    let (mut depth, mut start, mut index) = (1, 0, 0);
    let mut after_group = false;
    let mut arms = Vec::new();
    while index < bytes.len() {
        match bytes[index] {
            b'@' if bytes.get(index + 1) == Some(&b'(') => {
                if start != index || after_group {
                    return None;
                }
                depth += 1;
                index += 2;
                start = index;
                continue;
            }
            byte @ (b'|' | b')') => {
                if !after_group {
                    arms.push(&rest[start..index]);
                }
                after_group = byte == b')';
                if after_group {
                    depth -= 1;
                    if depth == 0 {
                        return Some((arms, &rest[index + 1..]));
                    }
                }
                start = index + 1;
            }
            b'(' | b'[' | b']' | b'{' | b'}' | b',' => return None,
            _ if after_group => return None,
            _ => {}
        }
        index += 1;
    }
    None
}

/// Translate supported minimatch one-of and optional groups for globset,
/// without changing the caller's traversal or hidden-file policy. Multiple
/// arms keep adjacent segment stars from becoming a recursive globstar.
pub fn normalize_glob_groups(source: &str) -> std::borrow::Cow<'_, str> {
    if !source.contains("@(") && !source.contains("?(") {
        return source.into();
    }
    let mut result = String::with_capacity(source.len());
    for (index, segment) in source.split('/').enumerate() {
        if index > 0 {
            result.push('/');
        }
        // ?(a|b) is the same segment language as @(|a|b). Only apply
        // a lowered pattern if the complete segment parses: a failed or
        // class-contained optional operator must retain its original text.
        let optional;
        let pattern = if segment.contains("?(") && !segment.contains(['[', ']', '{', '}', '\\']) {
            optional = segment.replace("?(", "@(|");
            optional.as_str()
        } else {
            segment
        };
        let checkpoint = result.len();
        if !append_one_of(pattern, &mut result) {
            result.truncate(checkpoint);
            if !append_nested_literals(pattern, &mut result) {
                result.truncate(checkpoint);
                result.push_str(segment);
            }
        }
    }
    result.into()
}

// Emit independent groups in sequence instead of multiplying their choices.
fn append_one_of(segment: &str, result: &mut String) -> bool {
    if segment.contains("**") || !segment.contains("@(") {
        return false;
    }
    let mut remaining = segment;
    while let Some((prefix, rest)) = remaining.split_once("@(") {
        let Some((arms, suffix)) = one_of_arms(rest) else {
            return false;
        };
        let following = suffix
            .split_once("@(")
            .map_or(suffix, |(literal, _)| literal);
        let symbols: &[u8] = if arms.len() > 1 { b"-_.*?" } else { b"-_." };
        if !prefix
            .bytes()
            .chain(following.bytes())
            .all(|b| b.is_ascii_alphanumeric() || symbols.contains(&b))
        {
            return false;
        }
        result.push_str(prefix);
        // Isolate a lone wildcard as well: @(*)@(*) is two segment stars,
        // not a recursive globstar that can cross directory boundaries.
        if arms.len() > 1 || arms[0].contains(['*', '?']) {
            result.push('{');
            for (index, arm) in arms.iter().enumerate() {
                if index != 0 {
                    result.push(',');
                }
                result.push_str(arm);
            }
            if arms.len() == 1 {
                result.push(',');
                result.push_str(arms[0]);
            }
            result.push('}');
        } else {
            result.push_str(arms[0]);
        }
        remaining = suffix;
    }
    result.push_str(remaining);
    true
}

// A composed nested literal union can stay nested in globset. Do not
// enumerate the product of choices. Dot and non-literal branches require
// separate visibility and wildcard semantics and are not translated here.
fn append_nested_literals(segment: &str, result: &mut String) -> bool {
    if !segment.contains("@(") {
        return false;
    }
    let mut depth = 0;
    let mut chars = segment.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '@' if chars.next_if_eq(&'(').is_some() => {
                depth += 1;
                result.push('{');
            }
            ')' if depth > 0 => {
                depth -= 1;
                result.push('}');
            }
            '|' if depth > 0 => result.push(','),
            '-' | '_' => result.push(ch),
            ch if ch.is_ascii_alphanumeric() => result.push(ch),
            _ => return false,
        }
    }
    depth == 0
}

// On the empty lock key minimatch distinguishes one @() group (which
// must consume a component) from one ?() group or adjacent nullable
// groups. Disk traversal never enumerates the workspace root itself.
fn virtual_root_match(input: &str, full: &GlobMatcher, translated: bool) -> bool {
    if full.glob().glob() == "**" {
        return true;
    }
    if !translated || input.contains('/') || !full.is_match("") {
        return false;
    }
    if input.starts_with("@(") || input.starts_with("?(") {
        let mut depth = 0;
        let mut can_consume = false;
        let mut chars = input.chars().peekable();
        while let Some(ch) = chars.next() {
            match ch {
                '@' | '?' if chars.next_if_eq(&'(').is_some() => depth += 1,
                ')' => {
                    depth -= 1;
                    if depth == 0 {
                        if chars.peek().is_none() {
                            return input.starts_with('?') && can_consume;
                        }
                        break;
                    }
                }
                '|' => {}
                _ => can_consume = true,
            }
        }
    }
    true
}

impl Pattern {
    fn new(source: &str) -> Result<Self, Error> {
        let input = source;
        let source = normalize_glob_groups(input);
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
        let virtual_root = virtual_root_match(input, &full, source.as_ref() != input);
        Ok(Self {
            full,
            parent,
            virtual_root,
            directory_only: source.ends_with('/'),
            parts,
        })
    }

    fn lock_match(&self, key: &str) -> bool {
        if key.is_empty() {
            return self.virtual_root;
        }
        !self.directory_only && self.full.is_match(key) && self.visible(key, true)
    }

    fn directory_match(&self, key: &str) -> bool {
        self.ignore_match(key) && self.visible(key, false)
    }

    // glob's Ignore class always matches dot directories on disk. The
    // virtual implementation uses minimatch's ordinary dot rules instead.
    fn ignore_match(&self, key: &str) -> bool {
        self.full.is_match(key)
            || self.parent.as_ref().map_or_else(
                || self.full.glob().glob().strip_suffix("/**") == Some(key),
                |p| p.is_match(key),
            )
    }

    fn visible(&self, key: &str, virtual_key: bool) -> bool {
        (!key.starts_with('.') && !key.contains("/.")) || self.prefix_match(key, virtual_key)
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
                // A recursive suffix can explicitly descend into a named
                // hidden subtree. A simple globstar walk skips dot entries.
                if !parts.any(|p| p.matches(name))
                    || (!virtual_key && !parts.clone().any(Segment::globstar))
                {
                    return false;
                }
            } else if !parts.next().is_some_and(|p| p.matches(name)) {
                return false;
            }
        }
        true
    }
}

/// Match a complete inventory path without filesystem traversal. This uses
/// the same minimatch segment and dot rules as virtual workspace discovery.
pub struct PathPattern {
    compiled: Pattern,
    extended: bool,
}

impl PathPattern {
    pub fn new(pattern: &str) -> Result<Self, Error> {
        // minimatch collapses separator runs. They can also arise when
        // npm converts a backslash before a glob operator into a slash.
        let collapsed;
        let pattern = if pattern.contains("//") {
            let mut value = String::with_capacity(pattern.len());
            for ch in pattern.chars() {
                if ch != '/' || !value.ends_with('/') {
                    value.push(ch);
                }
            }
            collapsed = value;
            &collapsed
        } else {
            pattern
        };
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
            let Some(body) = source
                .strip_prefix(['+', '*', '?', '!'])
                .and_then(|s| s.strip_prefix('('))
                .and_then(|s| s.strip_suffix(')'))
            else {
                continue;
            };
            if body.contains(['(', ')', '[', ']', '{', '}', ',', '\\'])
                || body.split('|').any(str::is_empty)
            {
                continue;
            }
            if source.starts_with('!') {
                let choices = body
                    .split('|')
                    .map(Segment::new)
                    .collect::<Result<_, _>>()?;
                *part = Segment::Excluded(choices);
                extended = true;
                continue;
            }
            if body.contains(['*', '?']) {
                continue;
            }
            // A path component cannot be empty. ?() accepts one arm, and
            // both *() and +() accept one or more complete literal arms.
            *part = if source.starts_with('?') {
                if body.contains('|') {
                    Segment::new(&format!("{{{}}}", body.replace('|', ",")))?
                } else {
                    Segment::Literal(body.into())
                }
            } else {
                Segment::Repeated(body.split('|').map(Box::from).collect())
            };
            extended = true;
        }
        Ok(Self { compiled, extended })
    }

    pub fn is_match(&self, key: &str) -> bool {
        if !self.extended {
            return self.compiled.full.is_match(key) && self.compiled.visible(key, true);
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

fn append_negated_patterns(items: &[Value]) -> Result<Patterns, Error> {
    let mut negated = Vec::<Pattern>::new();
    let mut positive = Vec::new();
    for item in items {
        let input = item
            .as_str()
            .ok_or_else(|| error("EWORKSPACESCONFIG", "workspace pattern must be a string"))?;
        let pattern = input.trim_start_matches('!');
        let negate = (input.len() - pattern.len()) % 2 == 1;
        let pattern = pattern
            .strip_prefix("./")
            .unwrap_or(pattern)
            .trim_start_matches('/');
        let pattern = workspace_pattern(pattern);
        if negate {
            negated.push(Pattern::new(&pattern)?);
        } else {
            // appendNegatedPatterns advances its index after splicing a
            // matching exclusion. Keep the next entry unconditionally,
            // without repeatedly shifting the remaining vector.
            let mut skip = false;
            negated.retain(|n| {
                skip = !skip && n.lock_match(&pattern);
                !skip
            });
            positive.push(pattern);
        }
    }
    positive.retain(|p| !negated.iter().any(|n| n.lock_match(p)));
    Ok(Patterns {
        patterns: positive
            .iter()
            .map(|p| Pattern::new(p))
            .collect::<Result<_, _>>()?,
        negated,
    })
}

fn get_patterns(pkg: &Value) -> Result<Patterns, Error> {
    let Some(workspaces) = pkg.get("workspaces") else {
        return Ok(Patterns::default());
    };
    let items = workspaces
        .get("packages")
        .and_then(Value::as_array)
        .or_else(|| workspaces.as_array())
        .ok_or_else(|| error("EWORKSPACESCONFIG", "workspaces config expects an Array"))?;
    append_negated_patterns(items)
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
    if lockfile.is_null() {
        return Err(error(
            "EMAPWORKSPACESLOCKFILE",
            "mapWorkspaces.virtual missing lockfile info",
        ));
    }
    let Some(packages) = lockfile.get("packages").and_then(Value::as_object) else {
        return Ok(Workspaces::new());
    };
    map_virtual_entries(
        packages.get("").unwrap_or(&Value::Null),
        packages.iter().map(|(path, value)| (path.as_str(), value)),
        cwd,
    )
}

/// Match borrowed package records using the effective root manifest. The
/// caller supplies entries in lockfile order, including the root if present.
/// Each pattern starts a fresh traversal of the same records.
pub fn map_virtual_entries<'a>(
    root: &Value,
    entries: impl Iterator<Item = (&'a str, &'a Value)> + Clone,
    cwd: &Path,
) -> Result<Workspaces, Error> {
    let patterns = get_patterns(root)?;
    let mut results = IndexMap::new();
    for pattern in patterns.patterns {
        for (key, pkg) in entries.clone() {
            if key.split('/').any(|s| s == "node_modules")
                || patterns.negated.iter().any(|n| n.lock_match(key))
                || !pattern.lock_match(key)
            {
                continue;
            }
            let path = cwd.join(key);
            let name = get_package_name(pkg, &path);
            results.insert(path, name);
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
    let excluded: IndexSet<&str> = patterns
        .negated
        .iter()
        .filter_map(|pattern| match pattern.parts.as_slice() {
            [Segment::Literal(name), Segment::Globstar] => Some(name.as_ref()),
            _ => None,
        })
        .collect();
    let allow_hidden = patterns.patterns.iter().any(|pattern| {
        let source = pattern.full.glob().glob();
        source != "." && source.contains('.')
    });
    WalkDir::new(cwd).into_iter().filter_entry(move |entry| {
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
        if entry.depth() != 1 {
            return true;
        }
        (!literals_only || roots.contains(name)) && !excluded.contains(name)
    })
}

fn map_with_reader(
    pkg: &Value,
    cwd: &Path,
    ignore: &[&str],
    mut read: impl FnMut(&Path) -> std::io::Result<Vec<u8>>,
) -> Result<Workspaces, Error> {
    if pkg.is_null() {
        return Err(error("EMAPWORKSPACESPKG", "mapWorkspaces missing pkg info"));
    }
    let mut patterns = get_patterns(pkg)?;
    if patterns.patterns.is_empty() {
        return Ok(Workspaces::new());
    }
    for p in ignore {
        patterns.negated.push(Pattern::new(p)?);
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
        if !patterns.negated.iter().any(|n| n.ignore_match(&key))
            && patterns.patterns.iter().any(|p| p.directory_match(&key))
        {
            // Only the first matching pattern affects insertion order.
            let order = patterns
                .patterns
                .iter()
                .position(|p| p.directory_match(&key) || p.prefix_match(&key, false));
            matches.push((order, key, entry.into_path()));
        }
    }
    // map-workspaces sorts glob results with localeCompare('en') before
    // grouping by declaration. Virtual maps keep the lockfile's key order.
    if matches.len() > 1 {
        let locale = icu_locale_core::locale!("en");
        let collator = Collator::try_new(locale.into(), Default::default())
            .expect("compiled English collation data");
        matches.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| collator.compare(&a.1, &b.1)));
    }
    let mut seen = IndexMap::<String, IndexSet<PathBuf>>::new();
    for (_, _, path) in &matches {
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
            Err(e) => return Err(error("EIO", format!("{}: {e}", manifest.display()))),
        };
        // @npmcli/package-json parses through json-parse-even-better-errors,
        // which consumes a single leading UTF-8 byte order mark.
        let source = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes);
        let pkg = serde_json::from_slice(source)
            .map_err(|e| error("EJSONPARSE", format!("{}: {e}", manifest.display())))?;
        seen.entry(get_package_name(&pkg, path))
            .or_default()
            .insert(path.clone());
    }
    let mut errors = vec!["must not have multiple workspaces with the same name".to_owned()];
    let mut result = Workspaces::new();
    for (name, paths) in seen {
        if paths.len() > 1 {
            errors.push(format!(
                "package '{name}' has conflicts in the following paths:"
            ));
            errors.extend(paths.iter().map(|p| format!("    {}", p.display())));
        } else if let Some(path) = paths.into_iter().next() {
            result.insert(name, path);
        }
    }
    if errors.len() > 1 {
        return Err(error("EDUPLICATEWORKSPACE", errors.join("\n")));
    }
    Ok(result)
}

// Keep the JS options envelope separate from the typed entry points above.
// A missing pkg or lockfile is distinct from an empty package object.
fn options_cwd(options: &Value) -> Result<PathBuf, Error> {
    match options["cwd"].as_str().filter(|s| !s.is_empty()) {
        Some(cwd) => Ok(PathBuf::from(cwd)),
        None => std::env::current_dir().map_err(|e| error("EIO", e.to_string())),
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
    let ignore = match &options["ignore"] {
        Value::Null => vec![],
        Value::String(s) => vec![s.as_str()],
        Value::Array(values) => values
            .iter()
            .map(|v| {
                v.as_str()
                    .ok_or_else(|| error("EWORKSPACESCONFIG", "ignore patterns must be strings"))
            })
            .collect::<Result<_, _>>()?,
        _ => return Err(error("EWORKSPACESCONFIG", "invalid ignore patterns")),
    };
    map_workspaces(pkg, &options_cwd(options)?, &ignore)
}

pub fn map_virtual_with_options(options: &Value) -> Result<Workspaces, Error> {
    let lock = &options["lockfile"];
    if missing(lock) {
        return Err(error(
            "EMAPWORKSPACESLOCKFILE",
            "mapWorkspaces.virtual missing lockfile info",
        ));
    }
    map_virtual(lock, &options_cwd(options)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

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

    #[test]
    fn adjacent_one_of_wildcards_stay_within_a_single_visible_segment() {
        let pattern = Pattern::new("dirs/@(*)@(*)").unwrap();
        for (key, wanted) in [
            ("dirs/team", true),
            ("dirs/.dot", false),
            ("dirs/nested/member", false),
        ] {
            assert_eq!(pattern.directory_match(key), wanted, "{key}");
            assert_eq!(pattern.lock_match(key), wanted, "{key}");
        }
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

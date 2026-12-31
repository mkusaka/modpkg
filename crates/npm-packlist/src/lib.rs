//! Directory package selection from npm-packlist/lib/index.js.
mod bundles;
pub use bundles::check_bundle_overrides;
use globset::GlobMatcher;
use ignore::gitignore::{Gitignore, GitignoreBuilder};
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    io,
    path::{Path, PathBuf},
    sync::LazyLock,
};
use walkdir::WalkDir;

fn normalized(s: &str) -> String {
    s.replace('\\', "/")
        .trim_start_matches("./")
        .trim_matches('/')
        .to_owned()
}

// globSync walks repeated separators and standalone dots as the same
// directory. This normalization is separate from bin paths.
fn files_pattern(entry: &str) -> String {
    // processPackage strips a leading slash before globSync resolves
    // a relative dot prefix, including on negated entries.
    let pattern = entry
        .strip_prefix('/')
        .unwrap_or(entry)
        .trim_start_matches("./")
        .trim_matches('/');
    if !pattern.contains("//") && !pattern.contains("/./") && !pattern.ends_with("/.") {
        return pattern.to_owned();
    }
    let mut result = String::with_capacity(pattern.len());
    for part in pattern.split('/') {
        if matches!(part, "" | ".") {
            continue;
        }
        if !result.is_empty() {
            result.push('/');
        }
        result.push_str(part);
    }
    result
}

struct FilesMatcher {
    include: GlobMatcher,
    filter: NameFilter,
}

enum NameFilter {
    All,
    Exclude(Box<GlobMatcher>),
    Repeat {
        stem: usize,
        suffix: usize,
        group: modpkg_map_workspaces::RepeatedGroup,
    },
}

fn literal(s: &str) -> bool {
    s.bytes()
        .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
}

const NOCASE: bool = cfg!(any(windows, target_os = "macos"));

// Use an ordinary glob to match the directories and fixed ends. Only
// the intervening basename bytes can be consumed by the repeated group.
fn repeated_basename(pattern: &str) -> Option<FilesMatcher> {
    let (prefix, rest) = pattern.split_once('(')?;
    let optional = prefix.ends_with('*');
    let prefix = prefix.strip_suffix(['+', '*'])?;
    let (directories, stem) = prefix.rsplit_once('/').unwrap_or(("", prefix));
    let (body, suffix) = rest.split_once(')')?;
    if !literal(stem)
        || !directories.split('/').all(|dir| dir == "**" || literal(dir))
        || !literal(suffix)
        || !body.split('|').all(literal)
    {
        return None;
    }
    let folded;
    let body = if NOCASE {
        folded = body.to_ascii_lowercase();
        &folded
    } else {
        body
    };
    Some(FilesMatcher {
        include: compile_files_glob(&format!("{prefix}*{suffix}"), true)?,
        filter: NameFilter::Repeat {
            stem: stem.len(),
            suffix: suffix.len(),
            group: modpkg_map_workspaces::RepeatedGroup::new(body, optional)?,
        },
    })
}

// globSync evaluates a negative basename extglob within a single path
// component. The files[] rule sign is applied separately to the result.
// Allow ordinary basename wildcards, never nested extglobs or separators.
fn negative_basename(pattern: &str) -> Option<(String, String)> {
    let (prefix, rest) = pattern.split_once("!(")?;
    let (directories, stem) = prefix.rsplit_once('/').unwrap_or(("", prefix));
    let (arms, suffix) = rest.split_once(')')?;
    let simple = |s: &str| !s.contains("**") && s.split(['*', '?']).all(literal);
    // A literal stem fixes the start of the negative match. A wildcard
    // stem could backtrack, so it cannot use this two-glob translation.
    if !literal(stem)
        || !directories.split('/').all(|dir| dir == "**" || literal(dir))
        || suffix.starts_with('*') && !arms.split('|').all(literal)
        || !arms.split('|').all(|arm| !arm.is_empty() && simple(arm))
    {
        return None;
    }
    // Minimatch appends a following extension group to both the
    // positive match and every excluded arm. Keep the alternatives
    // grouped, so !(dev).@(js|mjs) still accepts dev.min.js.
    let expanded;
    let suffix = if simple(suffix) {
        suffix
    } else {
        let extensions = suffix.strip_prefix(".@(")?.strip_suffix(')')?;
        let valid = |ext: &str| !ext.is_empty() && literal(ext);
        if !extensions.split('|').all(valid) {
            return None;
        }
        expanded = file_extglobs(suffix)?;
        &expanded
    };
    let exclude = if arms.contains('|') {
        format!("{prefix}{{{}}}{suffix}", arms.replace('|', ","))
    } else {
        format!("{prefix}{arms}{suffix}")
    };
    // A leading suffix star participates in every denied arm. Collapse
    // it only in the positive glob so an adjacent star never becomes
    // a recursive ** component.
    let tail = suffix.strip_prefix('*').unwrap_or(suffix);
    Some((format!("{prefix}*{tail}"), exclude))
}

fn files_matcher(entry: &str) -> Option<FilesMatcher> {
    // globSync uses backslashes as escapes on every platform. A backslash
    // before a separator stays in that segment, which cannot name a
    // portable package member.
    if entry.contains("\\/") {
        return None;
    }
    let mut pattern = files_pattern(entry);
    // globSync folds ordinary parent pairs even if the intermediate
    // directory does not exist. Match only paths from the root walk,
    // never join the user's pattern to a filesystem path.
    // processPackage removes one leading slash before globSync runs.
    // Keep multiple leading separators out of relative parent folding.
    if !entry.starts_with("//")
        && !entry.contains('\\')
        && let Some(folded) = modpkg_map_workspaces::fold_parents(&pattern)
    {
        pattern = folded;
    }
    if pattern.is_empty() {
        return None;
    }
    if let Some(matcher) = repeated_basename(&pattern) {
        return Some(matcher);
    }
    if let Some((include, exclude)) = negative_basename(&pattern) {
        return Some(FilesMatcher {
            include: compile_files_glob(&include, true)?,
            filter: NameFilter::Exclude(Box::new(compile_files_glob(&exclude, true)?)),
        });
    }
    // A literal brace without alternatives is not a one-item
    // selection. Keep existing character classes and ranges intact.
    if modpkg_map_workspaces::lone_brace(&pattern)
        || pattern.contains(['{', '}'])
            && !pattern.contains([',', '[', ']'])
            && !pattern.contains("..")
    {
        pattern = pattern.replace('{', "[{]").replace('}', "[}]");
    }
    if let Some(range) = modpkg_map_workspaces::brace_range(&pattern) {
        pattern = range;
    }
    if let Some(extglob) = file_pattern_groups(&pattern) {
        pattern = extglob;
    }
    // npm-packlist v11 ignores malformed globs. globSync expands
    // both branches of index{,.min}.js for entries of either sign.
    let magic = pattern.contains(['*', '?', '[']);
    Some(FilesMatcher {
        include: compile_files_glob(&pattern, magic)?,
        filter: NameFilter::All,
    })
}

fn compile_files_glob(pattern: &str, magic: bool) -> Option<GlobMatcher> {
    modpkg_map_workspaces::compile_glob(pattern, true, NOCASE && magic).ok()
}

// A pipe inside a class is literal. Do not split a class into multiple
// globset alternatives or reinterpret an incomplete class as an arm.
fn independent_classes(body: &str) -> bool {
    let mut inside = false;
    for byte in body.bytes() {
        match byte {
            b'[' if !inside => inside = true,
            b']' if inside => inside = false,
            b'[' | b']' => return false,
            b'|' if inside => return false,
            _ => {}
        }
    }
    !inside
}

// globSync recognizes alternation and optional groups inside files
// patterns. Keep the groups independent instead of expanding every
// combination. Leave nested groups and character classes untouched.
fn file_extglobs(mut pattern: &str) -> Option<String> {
    if !pattern.contains("@(") && !pattern.contains("?(") {
        return None;
    }
    // Brace expansion precedes extglob parsing. Independent alternations
    // can stay side by side in globset without enumerating the product.
    let mut tail = pattern;
    while let Some((before, rest)) = tail.split_once('{') {
        let (arms, after) = rest.split_once('}')?;
        if before.contains('}')
            || before.rsplit(']').next()?.contains('[')
            || !arms.contains(',')
            || arms.contains(['{', '(', ')'])
        {
            return None;
        }
        tail = after;
    }
    if tail.contains('}') {
        return None;
    }
    let mut result = String::with_capacity(pattern.len());
    while let Some((prefix, rest)) = pattern.split_once('(') {
        let optional = prefix.ends_with('?');
        let prefix = prefix.strip_suffix(['@', '?'])?;
        let (body, suffix) = rest.split_once(')')?;
        // Keep classes outside the group intact. Do not expand a
        // parenthesis in a class or split its literal pipe into arms.
        if prefix.contains(')')
            || prefix.rsplit(']').next()?.contains('[')
            || body.contains(['(', '/', ',', '{', '}'])
            || !independent_classes(body)
            || body.contains("**")
        {
            return None;
        }
        result.push_str(prefix);
        if body.trim_matches('|').is_empty() {
            // Removing an empty inline group must not expose a leading
            // rule marker or turn two independent stars into a globstar.
            if !can_omit_group(&result, suffix) {
                return None;
            }
            pattern = suffix;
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
            // A single alternative keeps its wildcards within the segment.
            // Dropping the wrapper must never create a recursive globstar.
            if result.ends_with('*') && body.starts_with('*')
                || body.ends_with('*') && suffix.starts_with('*')
            {
                return None;
            }
            result.push_str(body);
        }
        pattern = suffix;
    }
    if pattern.contains(')') {
        return None;
    }
    result.push_str(pattern);
    Some(result)
}

// A class or brace in one directory does not prevent an independent
// extglob in another segment. Keep nested or split groups unsupported.
fn file_pattern_groups(pattern: &str) -> Option<String> {
    if !pattern.contains('/') || !pattern.contains(['[', ']', '{', '}']) {
        return file_extglobs(pattern);
    }
    if !pattern.contains("@(") && !pattern.contains("?(") {
        return None;
    }
    let mut result = String::with_capacity(pattern.len());
    for (i, part) in pattern.split('/').enumerate() {
        if i != 0 {
            result.push('/');
        }
        if part.contains(['(', ')']) {
            result.push_str(&file_extglobs(part)?);
        } else {
            result.push_str(part);
        }
    }
    Some(result)
}

pub fn bins(pkg: &Value) -> Vec<String> {
    // A trailing separator survives npm-normalize-package-bin and
    // marks a directory, so it must not force in a same-named file.
    let bin_target = |s: &str| {
        let path = s.replace('\\', "/");
        collapse_slashes(path.trim_start_matches("./").trim_start_matches('/'))
    };
    match &pkg["bin"] {
        // A string bin derives its key from the declared package name.
        // A dependency alias does not make a nameless bin executable.
        Value::String(s) if pkg["name"].is_string() => vec![bin_target(s)],
        Value::Array(a) => a.iter().filter_map(Value::as_str).map(bin_target).collect(),
        Value::Object(m) => m
            .values()
            .filter_map(Value::as_str)
            .map(bin_target)
            .collect(),
        _ => vec![],
    }
}

// ignore-walk uses minimatch nocase without the Unicode flag. Like
// RegExp /i, use a single uppercase UTF-16 unit for non-ASCII literals,
// ignoring expansions and non-ASCII characters that uppercase to ASCII.
// Keep ASCII lowercase to share the default exclusions' lookup key.
fn strict_key(path: &str) -> String {
    path.chars()
        .map(|c| {
            if c.is_ascii() {
                return c.to_ascii_lowercase();
            }
            let mut upper = c.to_uppercase();
            let first = upper.next().unwrap();
            if first.is_ascii() || first.len_utf16() != 1 || upper.next().is_some() {
                c
            } else {
                first
            }
        })
        .collect()
}

fn mandatory(key: &str) -> bool {
    if key.eq_ignore_ascii_case("package.json") {
        return true;
    }
    // The strict readme{,.*[^~$]} pattern needs at least one character
    // after the dot. A bare stem is also mandatory.
    let empty_suffix = key.split_once('.').is_some_and(|(_, ext)| ext.is_empty());
    if key.contains('/') || key.ends_with(['~', '$']) || empty_suffix {
        return false;
    }
    let stem = key.split('.').next().unwrap_or_default();
    ["readme", "license", "licence", "copying"]
        .iter()
        .any(|name| stem.eq_ignore_ascii_case(name))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Root,
    Link,
    Installed,
    NoManifest,
}

fn excluded(lower: &str, kind: Kind, required: bool) -> bool {
    let mut parts = lower.split('/');
    let root = parts.next().unwrap_or_default();
    if root == "node_modules" {
        return true;
    }
    // Strict exclusions apply to a root entry and its whole subtree.
    if kind != Kind::NoManifest
        && matches!(
            root,
            "package-lock.json"
                | "npm-shrinkwrap.json"
                | "pnpm-lock.yaml"
                | "yarn.lock"
                | "bun.lockb"
                | "bun.lock"
                | ".npm-extension.cjs"
                | ".npm-extension.mjs"
        )
    {
        return true;
    }
    // Root entry points can override *.orig and directory defaults.
    // Child walkers still exclude a nested target such as x/a.orig.
    let defaults = matches!(kind, Kind::Root | Kind::Link);
    // Each child PackWalker injects the default rules at its own root.
    // In particular, /build/config.gypi depends on the immediate parent.
    let mut parent = "";
    for (depth, name) in std::iter::once(root).chain(parts).enumerate() {
        if matches!(name, ".npmrc" | ".git" | ".svn" | ".hg" | "cvs") || name.contains('*') {
            return true;
        }
        if !defaults {
            continue;
        }
        let under_dir = parent == "archived-packages" || parent == "build" && name == "config.gypi";
        if matches!(name, "npm-debug.log" | ".ds_store" | ".lock-wscript")
            || under_dir && !(required && depth == 1)
            || name.starts_with(".wafpickle-")
            || name.starts_with("._")
            || name.ends_with(".orig") && !(required && root == lower)
            || name != ".swp" && name.starts_with('.') && name.ends_with(".swp")
        {
            return true;
        }
        parent = name;
    }
    false
}

// globSync uses minimatch. With an ASCII pattern, ? and character
// classes consume UTF-16 code units rather than individual UTF-8 bytes.
// The surrogate path is used only for matching, never for filesystem I/O.
fn glob_match(path: &Path, matcher: &GlobMatcher) -> bool {
    let pat = matcher.glob().glob();
    if path.as_os_str().is_ascii() && !pat.contains("[:punct:]")
        || !pat.contains(['?', '['])
        || pat.contains('\0')
    {
        return matcher.is_match(path);
    }
    let Some(key) = path.to_str() else {
        return false;
    };
    modpkg_map_workspaces::glob_match(matcher, key)
}

impl FilesMatcher {
    fn matches(&self, path: &Path) -> bool {
        if !glob_match(path, &self.include) {
            return false;
        }
        match &self.filter {
            NameFilter::All => true,
            NameFilter::Exclude(glob) => !glob_match(path, glob),
            NameFilter::Repeat {
                stem,
                suffix,
                group,
            } => {
                let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
                    return false;
                };
                let Some(word) = name.get(*stem..name.len().saturating_sub(*suffix)) else {
                    return false;
                };
                if NOCASE {
                    group.is_match(&word.to_ascii_lowercase())
                } else {
                    group.is_match(word)
                }
            }
        }
    }
}

fn matches(path: &str, matcher: &FilesMatcher) -> bool {
    Path::new(path)
        .ancestors()
        .take_while(|p| !p.as_os_str().is_empty())
        .any(|p| matcher.matches(p))
}

fn ignore_path(dir: &Path) -> io::Result<Option<PathBuf>> {
    for filename in [".npmignore", ".gitignore"] {
        let path = dir.join(filename);
        match path.symlink_metadata() {
            Ok(meta) if meta.is_symlink() => {
                return Err(io::Error::other("refusing symlinked ignore file"));
            }
            Ok(_) => return Ok(Some(path)),
            Err(err) if err.kind() == io::ErrorKind::NotFound => {}
            Err(err) => return Err(err),
        }
    }
    Ok(None)
}

fn collapse_slashes(pattern: &str) -> String {
    if !pattern.contains("//") {
        return pattern.to_owned();
    }
    let mut result = String::with_capacity(pattern.len());
    for c in pattern.chars() {
        if c != '/' || !result.ends_with('/') {
            result.push(c);
        }
    }
    result
}

fn ignore_space(c: char) -> bool {
    c == '\u{feff}' || (c != '\u{85}' && c.is_whitespace())
}

// ignore-walk evaluates rules in source order, including matches against
// parent directories. Mirror directory matches on descendant files so a
// later "test" rule can override an earlier "!**/*.js" rule.
#[derive(Clone, Copy, Default)]
struct IgnoreEncoding {
    unit_match: bool,
    byte_sensitive: bool,
}

impl IgnoreEncoding {
    // Ordinary ASCII classes, including negated ranges, cannot
    // distinguish a non-ASCII code unit from NUL. POSIX classes may
    // change the regex's Unicode mode, so leave those rules alone.
    fn include(&mut self, text: &str) {
        self.unit_match |= text.contains(['?', '[']);
        self.byte_sensitive |= !text.is_ascii() || text.contains('\0') || text.contains("[:");
    }

    fn matched<'a>(
        &self,
        rules: &'a Gitignore,
        path: &Path,
    ) -> ignore::Match<&'a ignore::gitignore::Glob> {
        let subject = if self.unit_match && !self.byte_sensitive && !path.as_os_str().is_ascii() {
            ignore_subject(rules, path)
        } else {
            None
        };
        rules.matched_path_or_any_parents(subject.as_deref().unwrap_or(path), false)
    }
}

fn add_ignore_file(
    builder: &mut GitignoreBuilder,
    path: &Path,
    encoding: &mut IgnoreEncoding,
) -> io::Result<()> {
    if !path.is_file() {
        return Err(io::Error::other("expected a regular ignore file"));
    }
    // ignore-walk applies nocase to every ignore file on all platforms,
    // independently of the glob expansion used by package.json files[].
    builder.case_insensitive(true).map_err(io::Error::other)?;
    let contents = std::fs::read_to_string(path)?;
    for raw in contents.lines() {
        // ignore-walk trims each rule with String.trim before checking
        // comments and negations. A BOM can also precede a later rule.
        let mut line = raw.trim_matches(ignore_space);
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        // A BOM or a non-ASCII comment does not change how a later
        // ASCII pattern counts wildcard units.
        encoding.include(line);
        // Minimatch toggles negation on every leading '!'. Gitignore
        // understands one marker, so remove pairs before adding either rule.
        while let Some(rest) = line.strip_prefix("!!") {
            line = rest;
        }
        if matches!(line, "" | "!") {
            continue;
        }
        // A comment marker behind a pair of bangs is a literal filename.
        let escaped;
        if line.starts_with('#') {
            escaped = format!("\\{line}");
            line = &escaped;
        }
        // Minimatch.slashSplit collapses repeated separators before
        // matching. Preserve the leading double slash of Windows UNC paths.
        let mut collapsed;
        if line.contains("//") && !line.contains('\\') {
            let pattern = line.strip_prefix('!').unwrap_or(line);
            collapsed = collapse_slashes(line);
            if cfg!(windows) && pattern.starts_with("//") && !pattern.starts_with("///") {
                collapsed.insert(line.len() - pattern.len(), '/');
            }
            line = &collapsed;
        }
        // ignore-walk removes the negation before minimatch folds
        // parent segments. Never reinterpret a newly exposed marker.
        let reduced;
        if line.contains("/..") && !line.contains('\\') {
            let pattern = line.strip_prefix('!').unwrap_or(line);
            if let Some(mut folded) = modpkg_map_workspaces::fold_parents(pattern)
                && !folded.is_empty()
                && !folded.starts_with(['#', '!'])
            {
                if line.starts_with('!') {
                    folded.insert(0, '!');
                }
                reduced = folded;
                line = &reduced;
            }
        }
        // Ignore files use the same minimatch character classes as files[].
        // Translate these before GitignoreBuilder rejects a reversed pair.
        let ordered;
        if line.contains('[') && line.contains('-') {
            ordered = modpkg_map_workspaces::ordered_ranges(line);
            line = ordered.as_deref().unwrap_or(line);
        }
        // GitignoreBuilder drops empty brace alternatives. Keep each
        // variant adjacent to its siblings with the original rule sign.
        let ranged;
        let translated;
        if !line.contains('\\') {
            ranged = if modpkg_map_workspaces::lone_brace(line) {
                Some(line.replace('{', "[{]").replace('}', "[}]"))
            } else {
                modpkg_map_workspaces::brace_range(line)
            };
            line = ranged.as_deref().unwrap_or(line);
            let pattern = line.strip_prefix('!').unwrap_or(line);
            if !pattern.contains("?(") && !pattern.contains(['!', '#']) {
                translated = file_pattern_groups(line);
                line = translated.as_deref().unwrap_or(line);
            }
            add_ignore_variants(builder, line, 7)?;
        } else {
            add_ignore_rule(builder, line)?;
        }
    }
    Ok(())
}

// Match the ignore file relative to its real root. One NUL per non-ASCII
// UTF-16 unit cannot collide with literal text in these rules. This key
// is only passed to the matcher and never used for filesystem access.
fn ignore_subject(ignore: &Gitignore, path: &Path) -> Option<PathBuf> {
    let root = ignore.path();
    let relative = path.strip_prefix(root).ok()?.to_str()?;
    if relative.is_ascii() {
        return None;
    }
    let units: String = relative
        .encode_utf16()
        .map(|unit| {
            if unit < 128 {
                char::from(unit as u8)
            } else {
                '\0'
            }
        })
        .collect();
    Some(root.join(units))
}

// Seven binary choices produce at most 128 rules, matching the bound
// for numeric sequences. Emit leaves directly instead of collecting
// the product of optional suffixes such as pkg{,.min}.js{,.map}.
fn add_ignore_variants(
    builder: &mut GitignoreBuilder,
    line: &str,
    remaining: u8,
) -> io::Result<()> {
    if remaining > 0
        && let Some(arms) = optional_ignore(line).or_else(|| optional_brace(line))
    {
        for arm in arms {
            add_ignore_variants(builder, &arm, remaining - 1)?;
        }
        Ok(())
    } else {
        add_ignore_rule(builder, line)
    }
}

// An optional prefix can start a filename when omitting it still
// leaves a literal name or single wildcard. Never expose a rule marker,
// collapse a path component, or join two stars into a recursive wildcard.
fn can_omit_group(prefix: &str, suffix: &str) -> bool {
    if matches!(prefix, "" | "!") || prefix.ends_with('/') {
        // With dot:true an omitted stem can leave a dotfile such as
        // ".js". A lone dot or a parent component is never a filename.
        let literal = suffix.strip_prefix('.').unwrap_or(suffix);
        let class = suffix
            .strip_prefix('[')
            .and_then(|s| s.split_once(']'))
            .is_some_and(|(body, _)| !body.is_empty() && !body.contains(['[', '/']));
        return literal.starts_with(|c: char| c.is_ascii_alphanumeric())
            || class
            || (suffix.starts_with('?') && !suffix.starts_with("?("))
            || (suffix.starts_with('*') && !suffix.starts_with("**"));
    }
    !prefix.ends_with('*') || !suffix.starts_with('*')
}

// GitignoreBuilder discards the empty arm in e.g. index{,.min}.js.
// Split one optional group into two rules without constructing
// a Cartesian product or changing the meaning of adjacent wildcards.
fn optional_brace(line: &str) -> Option<[String; 2]> {
    if !line.contains('{') || line.contains(['(', ')']) {
        return None;
    }
    let mut rest = line;
    while let Some((before, tail)) = rest.split_once('{') {
        let (group, suffix) = tail.split_once('}')?;
        // Independent classes include those emitted for numeric ranges.
        // Leave groups that cross a class boundary to the base matcher.
        if before.rsplit(']').next()?.contains('[')
            || group.contains('{')
            || !group
                .split(',')
                .all(|s| matches!(s, "[[]" | "]") || independent_classes(s))
        {
            return None;
        }
        rest = suffix;
        if !group.contains(',') || !group.split(',').any(str::is_empty) {
            continue;
        }
        let prefix = &line[..line.len() - tail.len() - 1];
        if !can_omit_group(prefix, suffix)
            || !group
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b".-_,+[]^`".contains(&b))
        {
            return None;
        }
        let parts: Vec<_> = group.split(',').filter(|s| !s.is_empty()).collect();
        let with = match parts.as_slice() {
            [] => return None,
            [one] => format!("{prefix}{one}{suffix}"),
            _ => format!("{prefix}{{{}}}{suffix}", parts.join(",")),
        };
        return Some([format!("{prefix}{suffix}"), with]);
    }
    None
}

// Keep expansion bounded and never join two stars or path segments.
// Other extglobs in either branch still use the ordinary translator.
fn optional_ignore(line: &str) -> Option<[String; 2]> {
    let (prefix, rest) = line.split_once("?(")?;
    let (body, suffix) = rest.split_once(')')?;
    if !can_omit_group(prefix, suffix)
        || line.strip_prefix('!').unwrap_or(line).contains(['!', '#'])
        || !body
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.|[]".contains(&b))
    {
        return None;
    }
    let with = file_pattern_groups(&line.replacen("?(", "@(", 1))?;
    let mut without = format!("{prefix}{suffix}");
    // Translate any later optional groups on both arms. The resulting
    // empty brace alternatives share the same bounded expansion budget.
    if without.contains("@(") || without.contains("?(") {
        without = file_pattern_groups(&without)?;
    }
    Some([without, with])
}

// Minimatch uses ECMAScript non-Unicode /i. Group non-ASCII BMP
// characters by equal single-unit uppercase mappings. These are the
// groups larger than a pair (including final sigma and titlecase).
const MULTI_CASE: &str = concat!(
    "µΜμ Ǆǅǆ Ǉǈǉ Ǌǋǌ Ǳǲǳ \u{345}Ιιι Ββϐ Εεϵ Θθϑ Κκϰ Ππϖ Ρρϱ Σςσ Φφϕ ",
    "Ввᲀ Ддᲁ Ооᲂ Ссᲃ Ттᲄᲅ Ъъᲆ Ѣѣᲇ ᲈꙊꙋ Ṡṡẛ",
);

// Globset applies byte-oriented case folding. Represent reversible
// non-ASCII BMP letter pairs explicitly for ignore-walk's nocase rules.
// Keep expansions, character classes and escaped syntax out of this pass.
fn ignore_case_pairs(line: &str) -> String {
    let mut result = String::with_capacity(line.len());
    for c in line.chars() {
        if !c.is_ascii() && c.len_utf16() == 1 {
            if let Some(group) = MULTI_CASE.split(' ').find(|g| g.contains(c)) {
                result.push('{');
                for (i, member) in group.chars().enumerate() {
                    if i > 0 {
                        result.push(',');
                    }
                    result.push(member);
                }
                result.push('}');
                continue;
            }
            let lower = c.to_lowercase().next().unwrap();
            let upper = c.to_uppercase().next().unwrap();
            if lower != upper
                && (c == lower || c == upper)
                && !lower.is_ascii()
                && !upper.is_ascii()
                && lower.to_uppercase().eq([upper])
                && upper.to_lowercase().eq([lower])
            {
                result.push('{');
                result.push(lower);
                result.push(',');
                result.push(upper);
                result.push('}');
                continue;
            }
        }
        result.push(c);
    }
    result
}

fn add_ignore_rule(builder: &mut GitignoreBuilder, line: &str) -> io::Result<()> {
    let paired;
    let line = if !line.is_ascii() && !line.contains(['[', ']', '{', '}', '\\']) {
        paired = ignore_case_pairs(line);
        paired.as_str()
    } else {
        line
    };
    builder.add_line(None, line).map_err(io::Error::other)?;
    let (negate, pattern) = line.strip_prefix('!').map_or(("", line), |p| ("!", p));
    let pattern = pattern.trim_end_matches('/');
    if !pattern.is_empty() && !pattern.ends_with("/**") {
        let prefix = if pattern.contains('/') { "" } else { "**/" };
        builder
            .add_line(None, &format!("{negate}{prefix}{pattern}/**"))
            .map_err(io::Error::other)?;
    }
    Ok(())
}

pub fn packlist(root: &Path, pkg: &Value) -> io::Result<Vec<String>> {
    packlist_with_global(root, pkg, None)
}

pub fn packlist_with_global(
    root: &Path,
    pkg: &Value,
    global_file: Option<&Path>,
) -> io::Result<Vec<String>> {
    packlist_for_workspace(root, pkg, global_file, None)
}

/// Apply the workspace ancestors' rules as defaults, before the global and
/// package-specific rules. Resolve patterns relative to the workspace itself.
pub fn packlist_for_workspace(
    root: &Path,
    pkg: &Value,
    global_file: Option<&Path>,
    workspace_prefix: Option<&Path>,
) -> io::Result<Vec<String>> {
    Ok(packlist_report(root, pkg, global_file, workspace_prefix, &[])?.files)
}

#[derive(Debug, Default)]
pub struct Report {
    links: HashMap<String, PathBuf>,
    pub files: Vec<String>,
    pub warnings: Vec<(&'static str, String)>,
}

impl Report {
    /// Resolve an archive member against its original package directory.
    pub fn source(&self, root: &Path, member: &str) -> io::Result<PathBuf> {
        let source = root.join(member);
        let real = source.canonicalize()?;
        for (location, dir) in &self.links {
            if let Ok(tail) = Path::new(member).strip_prefix(location) {
                if real == dir.join(tail) && source.symlink_metadata()?.is_file() {
                    return Ok(real);
                }
                return Err(io::Error::other("bundled link changed during traversal"));
            }
        }
        if !real.starts_with(root) || !source.symlink_metadata()?.is_file() {
            return Err(io::Error::other("pack input changed during traversal"));
        }
        Ok(source)
    }
}

/// Call the consumer once with the complete result, including walk errors.
pub fn packlist_with_callback<T>(
    root: &Path,
    pkg: &Value,
    callback: impl FnOnce(io::Result<Vec<String>>) -> T,
) -> T {
    callback(packlist(root, pkg))
}

/// Collect the paths and npm warning events for a selected project or workspace.
pub fn packlist_report(
    root: &Path,
    pkg: &Value,
    global_file: Option<&Path>,
    workspace_prefix: Option<&Path>,
    workspaces: &[PathBuf],
) -> io::Result<Report> {
    let mut builder = GitignoreBuilder::new(root);
    let mut encoding = IgnoreEncoding::default();
    if let Some(prefix) = workspace_prefix {
        let prefix = prefix.canonicalize()?;
        let absolute = root.canonicalize()?;
        let rel = absolute
            .strip_prefix(&prefix)
            .map_err(|_| io::Error::other("workspace outside project"))?;
        if rel.as_os_str().is_empty() {
            // Workspace defaults use ignore-walk's nocase matching even
            // when no on-disk ignore file has configured the builder.
            builder.case_insensitive(true).map_err(io::Error::other)?;
            for ws in workspaces {
                if let Ok(child) = ws.strip_prefix(&prefix)
                    && !child.as_os_str().is_empty()
                {
                    let text = child
                        .to_string_lossy()
                        .replace(std::path::MAIN_SEPARATOR, "/");
                    // A bare workspace name is a matchBase rule. A
                    // multi-component name matches only from the root.
                    encoding.include(&text);
                    let anchor = if text.contains('/') { "/" } else { "**/" };
                    builder
                        .add_line(None, &format!("{anchor}{text}"))
                        .map_err(io::Error::other)?;
                }
            }
        }
        let mut ancestor = prefix;
        for part in rel.components() {
            if let Some(path) = ignore_path(&ancestor)? {
                add_ignore_file(&mut builder, &path, &mut encoding)?;
            }
            ancestor.push(part);
        }
    }
    if let Some(file) = global_file
        && file.try_exists()?
    {
        if !file.is_file() {
            return Err(io::Error::other("Invalid global-ignore-file"));
        }
        add_ignore_file(&mut builder, file, &mut encoding)?;
    }
    let global = builder.build().map_err(io::Error::other)?;
    let mut warnings = vec![];
    let rules = Some((&global, encoding));
    let mut result = walk(root, pkg, rules, Kind::Root, &mut warnings)?;
    let links = bundles::gather(root, pkg, &mut result)?;
    sort_paths(&mut result);
    result.dedup();
    Ok(Report {
        links,
        files: result,
        warnings,
    })
}

// globSync's relativePosix only needs a new buffer for a native
// separator that differs from '/'. Delay owning other paths until pack.
fn relative_key(raw: &str) -> std::borrow::Cow<'_, str> {
    if cfg!(windows) && raw.contains('\\') {
        raw.replace('\\', "/").into()
    } else {
        raw.into()
    }
}

fn patch_paths(pkg: &Value, kind: Kind) -> Vec<String> {
    if kind != Kind::Root {
        return Vec::new();
    }
    // npm-packlist uses Object.values on any object, including arrays.
    let declared = &pkg["patchedDependencies"];
    // Object.values enumerates array-index properties before the remaining
    // keys. Keep declaration order for all other names, including "01".
    let mut entries: Vec<_> = declared.as_object().into_iter().flatten().collect();
    entries.sort_by_key(|(key, _)| {
        if key.starts_with('+') || (key.len() > 1 && key.starts_with('0')) {
            u32::MAX
        } else {
            key.parse::<u32>().unwrap_or(u32::MAX)
        }
    });
    entries
        .into_iter()
        .map(|(_, value)| value)
        .chain(declared.as_array().into_iter().flatten())
        .filter_map(Value::as_str)
        // A single root marker anchors an exclusion to the package,
        // never to the host filesystem. Discard remaining rooted paths.
        .map(|s| s.strip_prefix(['/', '\\']).unwrap_or(s))
        .filter(|s| !s.is_empty() && !s.starts_with(['/', '\\']) && !s.contains(':'))
        .map(normalized)
        .filter(|s| !s.split('/').any(|part| part == ".."))
        .collect()
}

fn walk(
    root: &Path,
    pkg: &Value,
    global: Option<(&Gitignore, IgnoreEncoding)>,
    kind: Kind,
    warnings: &mut Vec<(&'static str, String)>,
) -> io::Result<Vec<String>> {
    let mut required = bins(pkg);
    // ignore-walk trims the strict bin rules, while archive mode
    // checks continue to use the declared target spelling.
    for path in &mut required {
        path.truncate(path.trim_end_matches(ignore_space).len());
    }
    for key in ["main", "browser"] {
        if let Some(path) = pkg[key].as_str() {
            // processPackage interpolates main and browser directly into
            // anchored ignore rules. Unlike files[] or a normalized bin,
            // a leading "./" or a directory suffix does not match a file.
            // ignore-walk trims the entire "!/..." rule, so whitespace
            // after the initial slash is preserved but trailing space is not.
            let path = path.trim_end_matches(ignore_space).trim_start_matches('/');
            let mut path = collapse_slashes(path);
            if !path.contains('\\')
                && let Some(folded) = modpkg_map_workspaces::fold_parents(&path)
            {
                path = folded;
            }
            required.push(path);
        }
    }
    // Reuse the lowercase lookup key from default exclusions. A package
    // with many commands need not scan its bin list for each source file.
    for path in &mut required {
        if path.is_ascii() {
            path.make_ascii_lowercase();
        } else {
            *path = strict_key(path);
        }
    }
    required.sort_unstable();
    required.dedup();
    let patches = patch_paths(pkg, kind);
    let mut explicit: HashMap<_, _> = patches.iter().map(|p| (p.as_str(), false)).collect();
    // processPackage checks the glob expansion of each immediate parent
    // independently of whether the declared patch exists on disk.
    let mut patch_dirs: HashMap<_, _> = patches
        .iter()
        .filter_map(|key| key.rsplit_once('/'))
        .map(|(dir, _)| (root.join(dir), false))
        .collect();
    // Keep warning lookups case-sensitive (Array.includes), but match
    // strict patch exclusions with the same nocase policy as ignore-walk.
    let mut folded: HashSet<_> = patches.iter().map(|p| p.to_lowercase()).collect();
    for path in &patches {
        if !path.is_ascii() {
            folded.insert(strict_key(path));
        }
    }
    // processPackage uses for...of on a truthy files field. Treating a
    // malformed list as absent could pack every file in the directory.
    let characters;
    let whitelist = match &pkg["files"] {
        Value::Array(files) => Some(files.as_slice()),
        Value::String(s) if !s.is_empty() => {
            // A single character cannot express a negation with a pattern.
            // Repeated characters therefore need only one glob each.
            let mut seen = HashSet::new();
            characters = s
                .chars()
                .filter(|c| seen.insert(*c))
                .map(|c| Value::String(c.to_string()))
                .collect::<Vec<_>>();
            Some(characters.as_slice())
        }
        Value::Null | Value::Bool(false) | Value::String(_) => None,
        Value::Number(n) if n.as_f64() == Some(0.0) => None,
        _ => return Err(io::Error::other("files is not iterable")),
    };
    let mut rules = vec![];
    if let Some(files) = whitelist {
        for entry in files {
            // processPackage calls startsWith before the glob try/catch.
            let value = match entry {
                Value::String(value) => value,
                Value::Null => {
                    return Err(io::Error::other(
                        "Cannot read properties of null (reading 'startsWith')",
                    ));
                }
                _ => return Err(io::Error::other("entry.startsWith is not a function")),
            };
            let allow = !value.starts_with('!');
            let raw = value.trim_start_matches('!');
            if let Some(glob) = files_matcher(raw) {
                rules.push((glob, allow));
            }
            // Keep honoring existing exclusions written with native
            // Windows separators as well as the escaped glob.
            if !allow
                && raw.contains('\\')
                && let Some(glob) = files_matcher(&raw.replace('\\', "/"))
            {
                rules.push((glob, false));
            }
        }
    }
    let selected = |path: &Path| rules.iter().any(|(g, allow)| *allow && g.matches(path));
    // WalkDir is depth-first. Keep only active ancestors, so sibling
    // ignore files can be released as soon as their subtrees finish.
    struct LocalIgnore {
        depth: usize,
        rules: Gitignore,
        nested_package: bool,
        encoding: IgnoreEncoding,
    }
    let mut ignores = Vec::<LocalIgnore>::new();
    let mut result = Vec::new();
    let entries = WalkDir::new(root)
        .follow_links(false)
        .into_iter()
        .filter_entry(|e| {
            e.depth() == 0
                || !(e.depth() == 1 && e.file_name() == "node_modules")
                    && !matches!(
                        e.file_name().to_str(),
                        Some(".git" | ".svn" | ".hg" | "CVS")
                    )
        });
    for entry in entries {
        let entry = entry?;
        while ignores.last().is_some_and(|rule| rule.depth >= entry.depth()) {
            ignores.pop();
        }
        let path = entry.path();
        if entry.file_type().is_dir() {
            if !patch_dirs.is_empty()
                && let Some(named) = patch_dirs.get_mut(path)
            {
                let dir = path.strip_prefix(root).map_err(io::Error::other)?;
                *named = selected(dir);
            }
            if (entry.depth() > 0 || whitelist.is_none() && matches!(kind, Kind::Root | Kind::Link))
                && let Some(file) = ignore_path(path)?
            {
                // Report the file actually used. Do not probe both root
                // ignore files again solely for the fallback warning.
                if entry.depth() == 0 && kind == Kind::Root && file.ends_with(".gitignore") {
                    warnings.push((
                        "gitignore-fallback",
                        concat!(
                            "No .npmignore file found, using .gitignore for file exclusion. ",
                            "Consider creating a .npmignore file to explicitly control published files."
                        )
                        .into(),
                    ));
                }
                let mut builder = GitignoreBuilder::new(path);
                let mut encoding = IgnoreEncoding::default();
                add_ignore_file(&mut builder, &file, &mut encoding)?;
                let rules = builder.build().map_err(io::Error::other)?;
                // In a workspace tree npm-packlist gives a nested package.json
                // precedence over sibling ignore files. A negation there cannot
                // restore a file excluded by the parent. We still honor explicit
                // exclusions to avoid packing files marked private by a member.
                let nested_package = entry.depth() > 0
                    && pkg.get("workspaces").is_some()
                    && path
                        .join("package.json")
                        .symlink_metadata()
                        .is_ok_and(|m| m.is_file());
                ignores.push(LocalIgnore {
                    depth: entry.depth(),
                    rules,
                    nested_package,
                    encoding,
                });
            }
            continue;
        }
        if !entry.file_type().is_file() {
            continue;
        }
        let relative = path.strip_prefix(root).map_err(io::Error::other)?;
        let raw = relative
            .to_str()
            .ok_or_else(|| io::Error::other("invalid UTF-8 path"))?;
        let key = relative_key(raw);
        if let Some(named) = explicit.get_mut(key.as_ref()) {
            // Even a default ignore like *.orig participates in globSync.
            *named = selected(relative);
            continue;
        }
        let lowercase;
        let lower = if key.as_bytes().iter().any(u8::is_ascii_uppercase) {
            lowercase = key.to_ascii_lowercase();
            lowercase.as_str()
        } else {
            key.as_ref()
        };
        let canonical;
        let lookup = if (!folded.is_empty() || !required.is_empty()) && !key.is_ascii() {
            canonical = strict_key(&key);
            canonical.as_str()
        } else {
            lower
        };
        // main, browser and bin use the same nocase strict rules as
        // root documents. Keep all hard exclusions and declared patches.
        let forced = mandatory(&key)
            || required
                .binary_search_by(|name| name.as_str().cmp(lookup))
                .is_ok();
        if excluded(lower, kind, forced) {
            continue;
        }
        let mut included = whitelist.is_none();
        // Each matching files rule replaces the previous decision.
        // Stop at the last match, including a match on an ancestor.
        for (matcher, allow) in rules.iter().rev() {
            if matches(&key, matcher) {
                included = *allow;
                break;
            }
        }
        if !folded.is_empty()
            && (folded.contains(lookup) || !key.is_ascii() && folded.contains(&key.to_lowercase()))
        {
            continue;
        }
        // npm-packlist injects these basenames as nocase default rules.
        // Keep the file lookup itself platform-specific in ignore_path.
        let ignore_file = entry.file_name().to_str().is_some_and(|name| {
            name.eq_ignore_ascii_case(".npmignore") || name.eq_ignore_ascii_case(".gitignore")
        });
        // The root files list can explicitly include an ignore file. Nested
        // ignores are applied in their own directories after the files list.
        let mut ignore_file_allowed = whitelist.is_some() && entry.depth() == 1;
        if included {
            if whitelist.is_none()
                && global.is_some_and(|(g, mode)| mode.matched(g, path).is_ignore())
            {
                included = false;
            }
            for ignore in ignores.iter().rev() {
                let rule = ignore.encoding.matched(&ignore.rules, path);
                if ignore.nested_package && rule.is_whitelist() {
                    continue;
                }
                if !rule.is_none() {
                    included = rule.is_whitelist();
                    ignore_file_allowed = included;
                    break;
                }
            }
        }
        if ignore_file && !ignore_file_allowed {
            continue;
        }
        if included || forced {
            result.push(key.into_owned());
        }
    }
    // Emit one warning per declaration in manifest order, independent
    // of filesystem enumeration and duplicate path aliases.
    for key in &patches {
        let parent_named = key
            .rsplit_once('/')
            .is_some_and(|(dir, _)| patch_dirs[&root.join(dir)]);
        if explicit[key.as_str()] || parent_named {
            warnings.push((
                "patched-dependencies",
                format!(
                    "excluding {key:?} from the package tarball: patch files in patchedDependencies must not be published"
                ),
            ));
        }
    }
    Ok(result)
}

// Both sort fields are suffixes of the original path. Most packed names
// already use lowercase ASCII, so retain an offset instead of two copies.
enum SortSuffix {
    Original(usize),
    Lowercase(String),
}

impl SortSuffix {
    fn new(path: &str, start: usize) -> Self {
        let part = &path[start..];
        let unchanged = |b: u8| b.is_ascii() && !b.is_ascii_uppercase();
        if part.bytes().all(unchanged) {
            Self::Original(start)
        } else {
            Self::Lowercase(part.to_lowercase())
        }
    }

    fn get<'a>(&'a self, path: &'a str) -> &'a str {
        match self {
            Self::Original(start) => &path[*start..],
            Self::Lowercase(text) => text,
        }
    }
}

fn sort_paths(paths: &mut [String]) {
    // PackWalker.sort compares lowercased extensions and basenames before the
    // original relative paths. All three comparisons use English collation.
    static ENGLISH: LazyLock<icu_collator::CollatorBorrowed<'static>> = LazyLock::new(|| {
        icu_collator::Collator::try_new(icu_locale_core::locale!("en").into(), Default::default())
            .expect("compiled English collation data")
    });
    if paths.len() < 2 {
        return;
    }
    let collator = LazyLock::force(&ENGLISH);
    let mut keys: Vec<_> = paths
        .iter_mut()
        .map(|key| {
            // node:path.extname includes the separator. In particular,
            // a trailing dot sorts after names without any extension.
            let start = key.rfind('/').map_or(0, |i| i + 1);
            let dot = match key[start..].rfind('.') {
                Some(index) if index > 0 => start + index,
                _ => key.len(),
            };
            let extension = SortSuffix::new(key, dot);
            let name = SortSuffix::new(key, start);
            (extension, name, std::mem::take(key))
        })
        .collect();
    keys.sort_by(|(ext_a, name_a, a), (ext_b, name_b, b)| {
        collator
            .compare(ext_a.get(a), ext_b.get(b))
            .then_with(|| collator.compare(name_a.get(a), name_b.get(b)))
            .then_with(|| collator.compare(a, b))
    });
    for (path, (_, _, key)) in paths.iter_mut().zip(keys) {
        *path = key;
    }
}

#[cfg(test)]
mod tests {
    // npm/npm-packlist v11.3.0 processPackage checks isProjectRoot
    // before iterating Object.values(patchedDependencies).
    #[test]
    fn patch_declarations_apply_only_to_the_project_root() {
        use super::{Kind, patch_paths};

        let pkg = serde_json::json!({
            "patchedDependencies":{"a":"./foo.patch","2":"bar.patch","1":null,"b":"foo.patch"}
        });
        let expected = ["bar.patch", "foo.patch", "foo.patch"];
        assert_eq!(patch_paths(&pkg, Kind::Root), expected);
        for kind in [Kind::Link, Kind::Installed, Kind::NoManifest] {
            assert!(patch_paths(&pkg, kind).is_empty());
        }
    }

    // npm/npm-packlist v11.3.0 lib/index.js defaults and strict rules:
    // nested paths retain mandatory exclusions even without default rules.
    #[test]
    fn nested_exclusions_distinguish_links_and_installed_dependencies() {
        use super::Kind::{Installed, Link, NoManifest, Root};
        use super::excluded;

        for kind in [Root, Link, Installed, NoManifest] {
            assert!(excluded("src/.git/config", kind, false));
            assert!(excluded("src/a*b", kind, false));
            assert!(excluded("node_modules/tool/index.js", kind, false));
            assert!(!excluded("src/package-lock.json", kind, false));
            let defaults = matches!(kind, Root | Link);
            assert_eq!(excluded("src/build/config.gypi", kind, false), defaults);
            assert_eq!(excluded("src/main.orig", kind, false), defaults);
            let strict = !matches!(kind, NoManifest);
            assert_eq!(excluded("package-lock.json/child", kind, false), strict);
        }
    }

    #[test]
    fn root_documents_require_a_nonempty_suffix_after_a_dot() {
        // npm-packlist v11.3.0 processPackage strict document rules
        // ignore case, even for suffixes covered by the default ignores.
        assert!(super::mandatory("PACKAGE.JSON"));
        assert!(!super::mandatory("sub/PACKAGE.JSON"));
        for stem in ["README", "License", "LICENCE", "copying", "rEaDmE"] {
            let path = format!("{stem}.orig");
            let lower = path.to_ascii_lowercase();
            let required = super::mandatory(&path);
            assert!(!super::excluded(&lower, super::Kind::Root, required));
            assert!(super::mandatory(stem));
            assert!(super::mandatory(&format!("{stem}..")));
            assert!(!super::mandatory(&format!("{stem}.")));
            assert!(!super::mandatory(&format!("{stem}.md~")));
            assert!(!super::mandatory(&format!("{stem}.md$")));
            assert!(!super::mandatory(&format!("sub/{stem}.md")));
        }
    }

    // npm/npm-packlist v11.3.0 lib/index.js PackWalker.sort.
    #[test]
    fn trailing_dot_is_a_distinct_extension() {
        let mut paths = ["a.", "z", ".x.", "b.js", ".hidden"].map(str::to_owned);
        super::sort_paths(&mut paths);
        assert_eq!(paths, [".hidden", "z", ".x.", "a.", "b.js"]);
    }

    // npm/npm-packlist v11.3.0 lib/index.js PackWalker.sort compares
    // text lexically, unlike the numeric order used in the CLI report.
    #[test]
    fn path_order_uses_case_folded_extensions_then_names_then_original_paths() {
        let files = ["a.JS", "A.js", "a/a.js", "x2.js", "x10.js", "a.TS"];
        let expected = ["a.JS", "A.js", "a/a.js", "x10.js", "x2.js", "a.TS"];
        let mut paths = files.map(str::to_owned);
        super::sort_paths(&mut paths);
        assert_eq!(paths, expected);
    }

    // npm/npm-packlist v11.3.0 PackWalker.sort lowercases basename and
    // extname separately. An uppercase parent is outside both fields.
    #[test]
    fn lowercase_sort_suffixes_share_the_original_path() {
        use super::SortSuffix;

        let path = "DIR/index.js";
        for start in [4, 9, path.len()] {
            let field = SortSuffix::new(path, start);
            assert!(std::ptr::eq(field.get(path), &path[start..]));
        }
        for (path, expected) in [("Main.JS", "main.js"), ("É.TS", "é.ts")] {
            let field = SortSuffix::new(path, 0);
            assert_eq!(field.get(path), expected);
        }
    }

    // npm/npm-packlist v11.3.0 processPackage, match.relativePosix().
    #[test]
    fn relative_keys_only_convert_native_separators() {
        use std::borrow::Cow;

        for raw in ["package.json", "dist/倉庫.js"] {
            assert!(matches!(super::relative_key(raw), Cow::Borrowed(_)));
        }
        let native = std::path::Path::new("lib").join("index.js");
        assert_eq!(
            super::relative_key(native.to_str().unwrap()),
            "lib/index.js"
        );
        #[cfg(unix)]
        assert_eq!(super::relative_key(r"a\b"), r"a\b");
    }

    #[test]
    fn sorting() {
        let mut paths = [
            "a/b/1",
            "cat",
            "dog",
            "chai",
            "package.json",
            "node_modules/b/c",
            "asdf.js",
            "node_modules/a/b/c",
            "a/b/c/d/e/f/g",
            "a/b/x/y",
        ]
        .map(str::to_owned);
        super::sort_paths(&mut paths);
        assert_eq!(
            paths,
            [
                "a/b/1",
                "node_modules/a/b/c",
                "node_modules/b/c",
                "cat",
                "chai",
                "dog",
                "a/b/c/d/e/f/g",
                "a/b/x/y",
                "asdf.js",
                "package.json"
            ]
        );
    }
}

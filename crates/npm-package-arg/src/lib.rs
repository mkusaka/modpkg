//! Rust port of npm-package-arg/lib/npa.js. See LICENSE and Cargo.toml.

use modpkg_node_semver::{Options, Range, SemVer};
use modpkg_validate_npm_package_name::validate_legacy;
use serde::Serialize;
use std::{
    fmt,
    path::{Component, Path, PathBuf},
};

mod git;

#[derive(Debug, PartialEq, Eq, Clone, Copy, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Version,
    Range,
    Tag,
    Alias,
    Remote,
    Directory,
    File,
    Git,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackageSpec {
    pub kind: Kind,
    pub registry: Option<bool>,
    pub base: Option<PathBuf>,
    pub name: Option<String>,
    pub scope: Option<String>,
    pub escaped_name: Option<String>,
    pub raw: String,
    pub raw_spec: String,
    pub save_spec: Option<String>,
    pub fetch_spec: Option<String>,
    pub git_range: Option<String>,
    pub git_committish: Option<String>,
    pub git_subdir: Option<String>,
    pub sub_spec: Option<Box<PackageSpec>>,
    pub hosted: Option<&'static str>,
}

// Result.toJSON drops hosted. JSON.stringify then omits undefined
// properties, but keeps explicit nulls, including a missing git ref.
impl Serialize for PackageSpec {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;

        let mut map = serializer.serialize_map(None)?;
        map.serialize_entry("type", &self.kind)?;
        if let Some(registry) = self.registry {
            map.serialize_entry("registry", &registry)?;
        }
        if let Some(base) = &self.base {
            map.serialize_entry("where", base)?;
        }
        map.serialize_entry("raw", &self.raw)?;
        if let Some(name) = &self.name {
            map.serialize_entry("name", name)?;
        }
        if let Some(escaped) = &self.escaped_name {
            map.serialize_entry("escapedName", escaped)?;
        }
        if let Some(scope) = &self.scope {
            map.serialize_entry("scope", scope)?;
        }
        map.serialize_entry("rawSpec", &self.raw_spec)?;
        map.serialize_entry("saveSpec", &self.save_spec)?;
        map.serialize_entry("fetchSpec", &self.fetch_spec)?;
        if let Some(range) = &self.git_range {
            map.serialize_entry("gitRange", range)?;
        }
        // setGitAttrs initializes gitCommittish to null only when the
        // fragment is empty. A path or range alone leaves it undefined.
        // Hosted URLs may carry the ref in a /tree/ path segment. The
        // saved spec contains its normalized fragment in either form.
        let saved = self.save_spec.as_deref().unwrap_or(&self.raw_spec);
        let no_ref = if self.kind != Kind::Git {
            false
        } else if self.hosted.is_some() && self.raw_spec.contains("%23") {
            // A decoded '#' in the owner or project is not a ref delimiter.
            modpkg_hosted_git_info::from_url(&self.raw_spec).is_some_and(|h| h.committish.is_none())
        } else {
            // fromURL reads the parsed hash, while saveSpec keeps the
            // original string. URL parsing strips trailing C0 and space.
            let url = if self.hosted.is_none() {
                saved.trim_end_matches(|c: char| c <= ' ')
            } else {
                saved
            };
            url.split_once('#').is_none_or(|(_, part)| part.is_empty())
        };
        if self.git_committish.is_some() || no_ref {
            map.serialize_entry("gitCommittish", &self.git_committish)?;
        }
        if let Some(subdir) = &self.git_subdir {
            map.serialize_entry("gitSubdir", subdir)?;
        }
        if let Some(sub) = &self.sub_spec {
            map.serialize_entry("subSpec", sub)?;
        }
        map.end()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error {
    pub code: &'static str,
    pub message: String,
}

impl std::error::Error for Error {}
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

/// Plain-object input to npm-package-arg. The caller's base takes
/// precedence over the object's `where` field (represented by `base`).
#[derive(Clone, Copy, Debug, Default)]
pub struct PackageRequest<'a> {
    pub name: Option<&'a str>,
    pub raw_spec: Option<&'a str>,
    pub raw: &'a str,
    pub base: Option<&'a Path>,
}

impl PackageRequest<'_> {
    pub fn parse(&self, base: Option<&Path>) -> Result<PackageSpec, Error> {
        let base = base
            .filter(|p| !p.as_os_str().is_empty())
            .or(self.base)
            .unwrap_or_else(|| Path::new(""));
        match (self.name, self.raw_spec) {
            (Some(name), Some(spec)) if !name.is_empty() && !spec.is_empty() => {
                resolve(Some(name), spec, base)
            }
            _ => npa(self.raw, base),
        }
    }
}

impl PackageSpec {
    /// Attach or replace the package name without changing the original
    /// request. As in Result.setName, validate before mutating any field.
    pub fn set_name(&mut self, name: &str) -> Result<&mut Self, Error> {
        validate_name(name, &self.raw)?;
        self.assign_name(name);
        Ok(self)
    }

    fn assign_name(&mut self, name: &str) {
        self.name = Some(name.into());
        self.scope = name.split_once('/').map(|(scope, _)| scope.to_owned());
        self.escaped_name = Some(name.replace('/', "%2f"));
    }

    /// npm-package-arg accepts previously parsed requests. A changed working
    /// directory can affect file specs, so resolve again against the new base.
    pub fn reparse(&self, base: Option<&Path>) -> Result<std::borrow::Cow<'_, Self>, Error> {
        let previous = self.base.as_deref().map(Path::as_os_str);
        let Some(base) = base.filter(|p| {
            let raw = p.as_os_str();
            !raw.is_empty() && Some(raw) != previous
        }) else {
            return Ok(std::borrow::Cow::Borrowed(self));
        };
        PackageRequest {
            name: self.name.as_deref(),
            raw_spec: Some(&self.raw_spec),
            raw: &self.raw,
            base: self.base.as_deref(),
        }
        .parse(Some(base))
        .map(std::borrow::Cow::Owned)
    }
}

impl fmt::Display for PackageSpec {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let spec = self
            .save_spec
            .as_deref()
            .filter(|s| !s.is_empty())
            .or(self.fetch_spec.as_deref())
            .filter(|s| !s.is_empty())
            .unwrap_or(&self.raw_spec);
        match (&self.name, spec.is_empty()) {
            (Some(name), false) => write!(f, "{name}@{spec}"),
            (Some(name), true) => f.write_str(name),
            (None, true) => f.write_str(&self.raw),
            (None, false) => f.write_str(spec),
        }
    }
}

fn error(code: &'static str, message: impl Into<String>) -> Error {
    Error {
        code,
        message: message.into(),
    }
}

fn file_type(s: &str) -> bool {
    // npm's isFileType is an ASCII suffix check. Avoid lowercasing
    // every dependency name and selector on the registry path.
    let bytes = s.as_bytes();
    [".tar", ".tar.gz", ".tgz", ".tar.zst", ".tzst"]
        .iter()
        .any(|ext| {
            let start = bytes.len().saturating_sub(ext.len());
            bytes[start..].eq_ignore_ascii_case(ext.as_bytes())
        })
}

fn protocol(s: &str) -> Option<&str> {
    let (prefix, _) = s.split_once(':')?;
    // npm-package-arg e63b9418 lib/npa.js: isURL matches the optional
    // git+ prefix case-insensitively, preserving the original save spec.
    let scheme = match prefix.split_once('+') {
        Some((git, scheme)) if git.eq_ignore_ascii_case("git") => scheme,
        Some(_) => return None,
        None => prefix,
    };
    (!scheme.is_empty() && scheme.bytes().all(|c| c.is_ascii_alphabetic())).then_some(prefix)
}

fn slash(s: &str) -> bool {
    s.contains('/') || (cfg!(windows) && s.contains('\\'))
}

fn scp(s: &str) -> bool {
    s.split_once('@').is_some_and(|(user, location)| {
        !user.is_empty()
            && location.split_once(':').is_some_and(|(host, path)| {
                !path.is_empty()
                    && !path.contains(['\r', '\n', '\u{2028}', '\u{2029}'])
                    && host
                        .split_once('.')
                        .is_some_and(|(first, rest)| !first.is_empty() && !rest.is_empty())
            })
    })
}

pub fn npa(arg: &str, base: &Path) -> Result<PackageSpec, Error> {
    npa_with_warnings(arg, base, |_| {})
}

/// Collect npm-package-arg diagnostics without logging from the parser.
pub fn npa_with_warnings(
    arg: &str,
    base: &Path,
    mut warn: impl FnMut(&str),
) -> Result<PackageSpec, Error> {
    parse(arg, base, false, &mut warn)
}

fn validate_name(name: &str, raw: &str) -> Result<(), Error> {
    if let Err(errors) = validate_legacy(name) {
        return Err(error(
            "EINVALIDPACKAGENAME",
            format!(
                "Invalid package name \"{name}\" of package \"{raw}\": {}.",
                errors.join("; ")
            ),
        ));
    }
    Ok(())
}

fn parse(
    mut arg: &str,
    base: &Path,
    in_alias: bool,
    warn: &mut dyn FnMut(&str),
) -> Result<PackageSpec, Error> {
    // fromAlias parses the inner request before reporting a nested alias.
    // Walk nested prefixes iteratively so the innermost validation error
    // wins without allocating intermediate results or recursing per alias.
    let mut nested = false;
    let result = loop {
        let (name, spec) = if protocol(arg).is_some() {
            (None, arg)
        } else if scp(arg) {
            let ssh = format!("git+ssh://{arg}");
            break resolve_inner(None, &ssh, base, arg.to_owned(), warn)?;
        } else {
            let split = arg
                .match_indices('@')
                .find(|(index, _)| *index > 0)
                .map(|(index, _)| arg.split_at(index));
            let name_part = split.map_or(arg, |(name, _)| name);
            if !name_part.starts_with('@') && (slash(name_part) || file_type(name_part)) {
                (None, arg)
            } else if let Some((name, tail)) = split {
                (Some(name), if tail.len() == 1 { "*" } else { &tail[1..] })
            } else if validate_legacy(arg).is_ok() {
                // Bare names already passed the same validation as set_name.
                let mut result = resolve_inner(None, "*", base, arg.to_owned(), warn)?;
                result.assign_name(arg);
                break result;
            } else {
                (None, arg)
            }
        };
        if in_alias
            && spec
                .get(..4)
                .is_some_and(|p| p.eq_ignore_ascii_case("npm:"))
        {
            if let Some(name) = name {
                validate_name(name, arg)?;
            }
            nested = true;
            arg = &spec[4..];
            continue;
        }
        break resolve_inner(name, spec, base, arg.to_owned(), warn)?;
    };
    if in_alias {
        if result.registry != Some(true) {
            return Err(error(
                "EINVALIDALIAS",
                "aliases only work for registry deps",
            ));
        }
        if result.name.is_none() {
            return Err(error("EINVALIDALIAS", "aliases must have a name"));
        }
        if nested {
            return Err(error("EINVALIDALIAS", "nested aliases not supported"));
        }
    }
    Ok(result)
}

pub fn resolve(name: Option<&str>, spec: &str, base: &Path) -> Result<PackageSpec, Error> {
    resolve_with_warnings(name, spec, base, |_| {})
}

pub fn resolve_with_warnings(
    name: Option<&str>,
    spec: &str,
    base: &Path,
    mut warn: impl FnMut(&str),
) -> Result<PackageSpec, Error> {
    // npm-package-arg e63b9418: Result checks the name for truthiness
    // before both constructing raw and calling setName.
    let name = name.filter(|n| !n.is_empty());
    let raw = name.map_or_else(|| spec.to_owned(), |n| format!("{n}@{spec}"));
    resolve_inner(name, spec, base, raw, &mut warn)
}

fn resolve_inner(
    name: Option<&str>,
    spec: &str,
    base: &Path,
    raw: String,
    warn: &mut dyn FnMut(&str),
) -> Result<PackageSpec, Error> {
    let mut res = PackageSpec {
        kind: Kind::Tag,
        registry: None,
        base: None,
        name: None,
        scope: None,
        escaped_name: None,
        raw,
        raw_spec: spec.into(),
        save_spec: None,
        fetch_spec: None,
        git_range: None,
        git_committish: None,
        git_subdir: None,
        sub_spec: None,
        hosted: None,
    };
    if let Some(name) = name {
        res.set_name(name)?;
    }
    // Bare package names and unversioned alias targets use "*". Neither
    // this nor an explicitly empty selector needs hosted or SemVer parsing.
    if matches!(spec, "*" | "") {
        res.registry = Some(true);
        res.fetch_spec = Some(spec.into());
        res.kind = Kind::Range;
        return Ok(res);
    }
    let scheme = protocol(spec).unwrap_or_default().to_ascii_lowercase();
    if scheme == "file"
        || scheme.len() == 1
        || spec.starts_with(['.', '/'])
        || spec.starts_with("~/")
        || (cfg!(windows) && spec.starts_with('\\'))
    {
        from_file(&mut res, base)?;
    } else if scheme == "npm" {
        let sub = parse(&spec[4..], base, true, warn)?;
        res.kind = Kind::Alias;
        res.registry = Some(true);
        res.sub_spec = Some(Box::new(sub));
    } else if !git::from_hosted_git(&mut res, spec, warn)? {
        if !scheme.is_empty() {
            git::from_url(&mut res, spec, &scheme, warn)?;
        } else if slash(spec) || file_type(spec) {
            from_file(&mut res, base)?;
        } else {
            // npm trims only the registry selector with ECMAScript String.trim().
            // A pasted BOM is whitespace there, but NEXT LINE is not.
            let selector = spec.trim_matches(|c: char| match c {
                '\u{feff}' => true,
                '\u{85}' => false,
                _ => c.is_whitespace(),
            });
            from_registry(&mut res, selector)?;
        }
    }
    Ok(res)
}

fn from_registry(res: &mut PackageSpec, spec: &str) -> Result<(), Error> {
    res.registry = Some(true);
    res.fetch_spec = Some(spec.to_owned());
    let options = Options {
        loose: true,
        include_prerelease: false,
    };
    res.kind = if SemVer::parse_with(spec, options).is_ok() {
        Kind::Version
    } else if Range::is_valid_with(spec, options) {
        Kind::Range
    } else if spec
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b))
    {
        Kind::Tag
    } else {
        return Err(error(
            "EINVALIDTAGNAME",
            format!(
                "Invalid tag name \"{spec}\" of package \"{}\": Tags may not have any characters that encodeURIComponent encodes.",
                res.raw
            ),
        ));
    };
    Ok(())
}

fn normalize(path: &Path) -> PathBuf {
    let mut result = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => (),
            Component::ParentDir => {
                result.pop();
            }
            _ => result.push(part),
        }
    }
    result
}

/// Convert an absolute path to a path relative to a normalized base.
pub fn relative(base: &Path, path: &Path) -> PathBuf {
    relative_path(base, path, false)
}

/// Node's path.resolve for one operand. Resolve lexically before any
/// filesystem access so cancelled components may be missing or symlinks.
pub fn node_resolve(path: &Path) -> std::io::Result<PathBuf> {
    let path = if path.as_os_str().is_empty() {
        Path::new(".")
    } else {
        path
    };
    std::path::absolute(path).map(|absolute| normalize(&absolute))
}

/// Node's path.relative resolves both operands against the current directory.
/// Work lexically so missing workspace targets and symlinks keep their names.
pub fn node_relative(base: &Path, path: &Path) -> std::io::Result<PathBuf> {
    let base = node_resolve(base)?;
    let target = node_resolve(path)?;
    Ok(relative_path(&base, &target, cfg!(windows)))
}

fn relative_path(base: &Path, path: &Path, fold_case: bool) -> PathBuf {
    let common = base
        .components()
        .zip(path.components())
        .take_while(|(a, b)| {
            a == b || fold_case && a.as_os_str().eq_ignore_ascii_case(b.as_os_str())
        })
        .count();
    let mut rel = PathBuf::new();
    for _ in base.components().skip(common) {
        rel.push("..");
    }
    rel.extend(path.components().skip(common));
    rel
}

// npm-package-arg fromFile decodes the standalone URL before resolving
// the home shorthand. In a URL, ".." can cancel an empty segment. Path
// components would collapse repeated separators before seeing the parent.
#[cfg(unix)]
fn url_path(source: &str) -> PathBuf {
    let mut parts = Vec::new();
    for part in source.split('/') {
        match part {
            "." => {}
            ".." => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }
    if matches!(source.rsplit('/').next(), Some("." | "..")) {
        parts.push("");
    }
    parts.join("/").into()
}

fn resolved_file(base: &Path, path: &Path) -> PathBuf {
    let joined = base.join(path);
    // npm resolves a second URL against where. Repeated separators
    // survive until dot removal in that URL too. Keep the absolute root
    // even when the path contains more parents than its base has parts.
    #[cfg(unix)]
    if let Some(raw) = joined.to_str().and_then(|s| s.strip_prefix('/'))
        && raw.contains("//")
        && raw.contains("/..")
    {
        return normalize(&Path::new("/").join(url_path(raw)));
    }
    normalize(&joined)
}

// Preserve the home shorthand in the saved spec. Like URL resolution,
// collapse dot segments within it and keep a final directory slash.
// A parent outside the home subtree must not be silently re-rooted.
#[cfg(not(unix))]
fn home_save(path: &Path, source: &str) -> PathBuf {
    if !source
        .split(std::path::is_separator)
        .any(|part| matches!(part, "." | ".."))
    {
        return path.to_owned();
    }
    let mut save = PathBuf::from("~");
    for component in path.components().skip(1) {
        match component {
            Component::ParentDir if save == Path::new("~") => return path.to_owned(),
            Component::ParentDir => {
                save.pop();
            }
            Component::CurDir => {}
            part => save.push(part),
        }
    }
    if source.ends_with(std::path::is_separator)
        || matches!(
            source.rsplit(std::path::is_separator).next(),
            Some("." | "..")
        )
    {
        save.push("");
    }
    save
}

fn from_file(res: &mut PackageSpec, base: &Path) -> Result<(), Error> {
    from_file_with(res, base, |path| std::path::absolute(path))
}

fn from_file_with(
    res: &mut PackageSpec,
    base: &Path,
    absolute: impl FnOnce(&Path) -> std::io::Result<PathBuf>,
) -> Result<(), Error> {
    res.kind = if file_type(&res.raw_spec) {
        Kind::File
    } else {
        Kind::Directory
    };
    let cwd;
    let base = if base.as_os_str().is_empty() {
        cwd = std::env::current_dir().map_err(|e| error("EINVALIDFILE", e.to_string()))?;
        cwd.as_path()
    } else {
        base
    };
    res.base = Some(base.to_owned());
    let base = normalize(&absolute(base).map_err(|_| {
        error(
            "EINVALIDFILE",
            "Invalid file: URL, must comply with RFC 8089",
        )
    })?);
    let source = res.raw_spec.strip_prefix("file:").unwrap_or(&res.raw_spec);
    // fromFile rewrites a leading dot segment before URL parsing. The URL
    // then discards trailing C0 controls except those that pathToFileURL
    // already escaped (NUL, tab, newline and carriage return).
    let first = source.trim_start_matches('/').split('/').next();
    let unescaped = |c| c <= '\x1f' && !matches!(c, '\0' | '\t' | '\r' | '\n');
    let source = source.trim_end_matches(unescaped);
    #[cfg(unix)]
    let original = source;
    let trimmed = source.trim_start_matches('/');
    // npm only rewrites one to three URL slashes before a relative segment.
    // Four or more keep a rooted POSIX path, including a literal /~/ directory.
    let source = if cfg!(unix) && source.starts_with("////") {
        source
    } else if matches!(first, Some("." | ".."))
        || trimmed.split('/').next() == Some("~")
        || (cfg!(windows) && trimmed.as_bytes().get(1) == Some(&b':'))
    {
        trimmed
    } else {
        source
    };
    // Arborist records canonical Windows drive paths with forward slashes.
    // Restore the verbatim prefix before interpreting file://folder below.
    #[cfg(windows)]
    let canonical_drive = res
        .raw_spec
        .strip_prefix("file://?/")
        .filter(|tail| {
            tail.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
                && tail.get(1..3) == Some(":/")
        })
        .map(|_| source.replace('/', r"\"));
    #[cfg(windows)]
    let source = canonical_drive.as_deref().unwrap_or(source);
    // npm's file://folder/subdir compatibility form is local. Passing
    // two leading slashes directly to Windows would create a UNC path.
    #[cfg(windows)]
    let source = if res.raw_spec.starts_with("file://")
        && source.starts_with("//")
        && !source.starts_with("///")
    {
        &source[1..]
    } else {
        source
    };
    // The URL form file:////host/share retains the UNC authority after
    // removing the two URL separators. Windows paths need native slashes.
    #[cfg(windows)]
    let unc = source
        .strip_prefix("////")
        .filter(|s| !s.starts_with('/'))
        .map(|tail| format!(r"\\{}", tail.replace('/', r"\")));
    #[cfg(windows)]
    let source = unc.as_deref().unwrap_or(source);
    let path = Path::new(source);
    // npm checks for a home marker on the standalone URL after dot removal.
    // Resolve ordinary paths against the base separately, preserving leading ..
    // and the root of an absolute URL whose tilde was cancelled.
    #[cfg(unix)]
    let normalized;
    #[cfg(unix)]
    let (path, home_path) = if source.split('/').any(|s| s == "~")
        && source.split('/').any(|s| matches!(s, "." | ".."))
    {
        // Beyond the three file URL slashes, each remaining slash is
        // an empty segment. A parent can cancel it and expose a tilde.
        normalized = url_path(source.strip_prefix("///").unwrap_or(trimmed));
        let ordinary = if path.starts_with("~") {
            Path::new(original)
        } else {
            path
        };
        (ordinary, normalized.as_path())
    } else {
        (path, path)
    };
    #[cfg(not(unix))]
    let home_path = path;
    let (fetch, save) = if let Ok(tail) = home_path.strip_prefix("~") {
        let home =
            std::env::home_dir().ok_or_else(|| error("EINVALIDFILE", "Missing home directory"))?;
        #[cfg(unix)]
        let save = home_path.to_owned();
        #[cfg(not(unix))]
        let save = home_save(home_path, source);
        (normalize(&home.join(tail)), save)
    } else {
        let resolved = resolved_file(&base, path);
        let save = if path.has_root() {
            resolved.clone()
        } else {
            // path.win32.relative compares path components without case.
            relative_path(&base, &resolved, cfg!(windows))
        };
        (resolved, save)
    };
    res.fetch_spec = Some(fetch.to_string_lossy().into_owned());
    let save = save.to_string_lossy().replace('\\', "/");
    // fromFile shortens exactly one slash after replacing backslashes.
    // On POSIX the fetch path still contains the literal filename bytes.
    // Keep native Windows UNC and verbatim drive paths unchanged.
    #[cfg(unix)]
    let save = if save.starts_with("//") {
        &save[1..]
    } else {
        &save
    };
    res.save_spec = Some(format!("file:{save}"));
    Ok(())
}

const REGISTRY: &str = "https://registry.npmjs.org";

pub fn to_purl(spec: &PackageSpec, registry: Option<&str>) -> Result<String, Error> {
    if spec.kind != Kind::Version {
        return Err(error(
            "EINVALIDPURLTYPE",
            format!(
                "Invalid type \"{}\" of package \"{}\": Purl can only be generated for \"version\" types.",
                format!("{:?}", spec.kind).to_lowercase(),
                spec.raw
            ),
        ));
    }
    // A bare selector can be a valid version without a package name.
    // Keep the native error code for the unnumbered TypeError from
    // res.name.replace(), rather than saying "version" is an invalid type.
    let name = spec.name.as_deref().ok_or_else(|| {
        error(
            "EINVALIDPURLTYPE",
            "Cannot read properties of undefined (reading 'replace')",
        )
    })?;
    let (prefix, name) = match name.strip_prefix('@') {
        Some(scoped) => ("pkg:npm/%40", scoped),
        None => ("pkg:npm/", name),
    };
    let (query, url) = match registry.filter(|r| *r != REGISTRY) {
        Some(url) => ("?repository_url=", url),
        None => ("", ""),
    };
    Ok([prefix, name, "@", &spec.raw_spec, query, url].concat())
}

#[cfg(test)]
mod tests {
    use super::*;

    // npm/npm-package-arg e63b9418 test/basic.js git+ssh without a
    // committish, extended to a hash cleared by fromURL before setGitAttrs.
    #[test]
    fn url_fragments_trimmed_to_empty_serialize_a_null_committish() {
        let base = Path::new(".");
        for suffix in ["", "#", "# ", "# \n\t", "#\u{1}"] {
            let raw = format!("git+ssh://git@notgithub.com/user/foo{suffix}");
            let spec = npa(&raw, base).unwrap();
            let json = serde_json::to_value(spec).unwrap();
            assert_eq!(json["saveSpec"], raw);
            assert_eq!(json["fetchSpec"], "ssh://git@notgithub.com/user/foo");
            assert_eq!(json.get("gitCommittish"), Some(&serde_json::Value::Null));
        }
        let encoded = npa("git+https://example.test/a.git#%20", base).unwrap();
        assert_eq!(encoded.git_committish.as_deref(), Some("%20"));
        let path = npa("git+https://example.test/a.git#path:dist ", base).unwrap();
        let json = serde_json::to_value(path).unwrap();
        assert_eq!(json["gitSubdir"], "/dist");
        assert!(json.get("gitCommittish").is_none());
    }

    // npm/npm-package-arg e63b9418 lib/npa.js fromAlias validates
    // the target before rejecting an otherwise valid nested alias.
    #[test]
    fn nested_aliases_preserve_inner_validation_errors() {
        let base = Path::new(".");
        for (raw, reason) in [
            ("a@npm:b@npm:c", "nested aliases not supported"),
            ("a@npm:b@npm:", "aliases must have a name"),
            ("a@npm:b@npm:.", "aliases only work for registry deps"),
        ] {
            let err = npa(raw, base).unwrap_err();
            assert_eq!(err.code, "EINVALIDALIAS");
            assert_eq!(err.message, reason);
        }
        let tag = npa("c@bad tag", base).unwrap_err();
        assert_eq!(npa("a@npm:b@npm:c@bad tag", base).unwrap_err(), tag);
        let deep = format!("{}c@bad tag", "npm:".repeat(2048));
        assert_eq!(npa(&deep, base).unwrap_err(), tag);
    }

    // npm/npm-package-arg e63b9418 lib/npa.js assigns the same fields
    // for a bare package and an explicit wildcard, except for raw.
    #[test]
    fn implicit_wildcards_keep_name_fields_in_aliases_too() {
        let base = Path::new(".");
        for name in ["foo", "@scope/bar", "legacyUpper"] {
            let bare = npa(name, base).unwrap();
            let mut explicit = npa(&format!("{name}@*"), base).unwrap();
            explicit.raw = name.into();
            assert_eq!(bare, explicit);
            let alias = npa(&format!("other@npm:{name}"), base).unwrap();
            assert_eq!(alias.sub_spec.as_deref(), Some(&bare));
        }
    }

    // npm/npm-package-arg e63b9418 test/purl.js "toPurl - invalid",
    // extended to version selectors without a name in lib/npa.js.
    #[test]
    fn unnamed_versions_fail_at_purl_name_conversion() {
        let base = Path::new(".");
        for raw in ["=1.2.3", " 1.2.3 ", "1.2.3+build.3"] {
            let spec = npa(raw, base).unwrap();
            assert_eq!(spec.kind, Kind::Version);
            let failure = to_purl(&spec, None).unwrap_err();
            assert_eq!(
                failure.message,
                "Cannot read properties of undefined (reading 'replace')"
            );
        }
        let tag = npa("foo@a.b.c", base).unwrap();
        let failure = to_purl(&tag, None).unwrap_err();
        assert_eq!(failure.code, "EINVALIDPURLTYPE");
        assert!(failure.message.starts_with(r#"Invalid type "tag""#));
    }

    // npm/npm-package-arg e63b9418 test/purl.js "toPurl - valid".
    // Keep the exact selector and all non-default registry text.
    #[test]
    fn purl_escapes_only_the_scope_prefix_and_uses_the_raw_version() {
        let base = Path::new(".");
        let spec = npa("@foo/bar@v1.2.3-alpha.1+build", base).unwrap();
        let plain = "pkg:npm/%40foo/bar@v1.2.3-alpha.1+build";
        assert_eq!(to_purl(&spec, Some(REGISTRY)).unwrap(), plain);
        let registry = "https://npm.pkg.github.com";
        let expected = format!("{plain}?repository_url={registry}");
        assert_eq!(to_purl(&spec, Some(registry)).unwrap(), expected);
        let plain = npa("foo@1.2.3", base).unwrap();
        assert_eq!(to_purl(&plain, None).unwrap(), "pkg:npm/foo@1.2.3");
    }

    // npm/npm-package-arg e63b9418 lib/npa.js Result synthesizes raw
    // only for resolve(), before trimming a registry selector.
    #[test]
    fn resolve_keeps_the_full_request_in_results_and_errors() {
        let base = Path::new(".");
        let raw = String::from("@scope/demo@  ^1 ");
        let buffer = raw.as_ptr();
        let name = Some("@scope/demo");
        let spec = resolve_inner(name, "  ^1 ", base, raw, &mut |_| {}).unwrap();
        assert_eq!(spec.raw.as_ptr(), buffer);
        assert_eq!(spec, resolve(name, "  ^1 ", base).unwrap());
        assert_eq!(spec.raw, "@scope/demo@  ^1 ");
        assert_eq!(spec.fetch_spec.as_deref(), Some("^1"));
        let err = resolve(name, " bad tag ", base).unwrap_err();
        assert!(
            err.message
                .contains(r#"of package "@scope/demo@ bad tag ""#)
        );
    }

    // npm/npm-package-arg e63b9418 lib/npa.js isFileType plus the
    // local zstd extensions. A suffix may start inside a UTF-8 character.
    #[test]
    fn archive_suffixes_are_ascii_case_insensitive_and_anchored() {
        for ext in [".TAR", ".TaR.Gz", ".TgZ", ".Tar.Zst", ".TZst"] {
            assert!(file_type(&format!("倉庫{ext}")));
            assert!(!file_type(&format!("倉庫{ext}.bak")));
        }
        for name in ["", "a", "pkg", "倉庫", "pkg.tar.gz\n"] {
            assert!(!file_type(name));
        }
    }

    // npm/npm-package-arg e63b9418 test/basic.js "parsed object",
    // "parsed object w/o where arg" and "`where` is reused".
    #[test]
    fn plain_object_requests_resolve_fields_before_falling_back_to_raw() {
        let here = Path::new("here");
        let other = Path::new("whatnot");
        let mut arg = PackageRequest {
            name: Some("foo"),
            raw_spec: Some("1.2.3"),
            raw: "./foo/bar",
            base: Some(here),
        };
        for base in [None, Some(other)] {
            assert_eq!(arg.parse(base).unwrap().to_string(), "foo@1.2.3");
        }
        arg.raw_spec = Some("");
        for base in [None, Some(Path::new(""))] {
            let expected = npa("./foo/bar", here).unwrap();
            assert_eq!(arg.parse(base).unwrap(), expected);
        }
        arg.name = None;
        arg.raw_spec = Some("1.2.3");
        let expected = npa("./foo/bar", other).unwrap();
        assert_eq!(arg.parse(Some(other)).unwrap(), expected);
    }

    // npm/npm-package-arg e63b9418 lib/npa.js Result.setName and
    // test/basic.js invalid/name, applied to an already resolved URL.
    #[test]
    fn setting_a_name_updates_scoped_fields_atomically() {
        let raw = "https://example.test/demo.tgz";
        let mut request = npa(raw, Path::new(".")).unwrap();
        let named = request.set_name("@scope/demo").unwrap();
        assert_eq!(named.scope.as_deref(), Some("@scope"));
        assert_eq!(named.escaped_name.as_deref(), Some("@scope%2fdemo"));
        assert_eq!(named.to_string(), format!("@scope/demo@{raw}"));

        let before = request.clone();
        let error = request.set_name("invalid/name").unwrap_err();
        assert_eq!(error.code, "EINVALIDPACKAGENAME");
        assert!(error.message.contains(raw));
        assert_eq!(request, before);

        request.set_name("demo").unwrap();
        assert_eq!(request.name.as_deref(), Some("demo"));
        assert!(request.scope.is_none());
        assert_eq!(request.escaped_name.as_deref(), Some("demo"));
        assert_eq!(request.raw, raw);
        assert_eq!(request.fetch_spec.as_deref(), Some(raw));
    }

    // Extend npm/npm-package-arg e63b9418 test/basic.js, file:/../path/to/foo
    // and file:////path/to/foo, across the relative URL compatibility boundary.
    #[cfg(unix)]
    #[test]
    fn four_slashes_keep_dot_and_tilde_paths_rooted() {
        let base = Path::new("/test/a/b");
        for (raw, fetch, save) in [
            ("file:///../pkg", "/test/a/pkg", "file:../pkg"),
            ("file:////../pkg", "/pkg", "file:/pkg"),
            ("file:////./pkg", "/pkg", "file:/pkg"),
            ("file:////~/pkg", "/~/pkg", "file:/~/pkg"),
            ("file://///../pkg", "/pkg", "file:/pkg"),
        ] {
            let spec = npa(raw, base).unwrap();
            assert_eq!(spec.fetch_spec.as_deref(), Some(fetch), "{raw}");
            assert_eq!(spec.save_spec.as_deref(), Some(save), "{raw}");
        }
    }

    // npm/npm-package-arg e63b9418 test/basic.js relative file: variants,
    // with an empty URL segment immediately before a parent component.
    #[cfg(unix)]
    #[test]
    fn parent_components_cancel_empty_segments_in_ordinary_urls() {
        let base = Path::new("/test/a/b");
        for (raw, fetch, save) in [
            ("file:foo//../bar", "/test/a/b/foo/bar", "file:foo/bar"),
            ("./foo//./../bar", "/test/a/b/foo/bar", "file:foo/bar"),
            ("file:foo//../../bar", "/test/a/b/bar", "file:bar"),
            ("file:/dir///../../bar", "/dir/bar", "file:/dir/bar"),
            ("file:../../x//../bar", "/test/x/bar", "file:../../x/bar"),
            ("file:~/../../x//../b", "/test/a/x/b", "file:../x/b"),
        ] {
            let spec = npa(raw, base).unwrap();
            assert_eq!(spec.fetch_spec.as_deref(), Some(fetch), "{raw}");
            assert_eq!(spec.save_spec.as_deref(), Some(save), "{raw}");
        }
    }

    // npm/npm-package-arg e63b9418 lib/npa.js pathToFileURL and fromFile,
    // extending test/basic.js file URL cases to unescaped trailing controls.
    #[cfg(unix)]
    #[test]
    fn file_urls_trim_only_controls_not_escaped_by_path_to_file_url() {
        let base = Path::new("/project/sub");
        for (raw, fetch, save) in [
            ("file:lib\x0b\x1f", "/project/sub/lib", "file:lib"),
            ("file:a\x1fb", "/project/sub/a\x1fb", "file:a\x1fb"),
            ("file:a\x1f\t", "/project/sub/a\x1f\t", "file:a\x1f\t"),
            ("file:foo.tgz\x0c", "/project/sub/foo.tgz", "file:foo.tgz"),
            ("file:/..\x1f", "/", "file:/"),
        ] {
            let spec = npa(raw, base).unwrap();
            assert_eq!(spec.raw_spec, raw);
            assert_eq!(spec.kind, Kind::Directory);
            assert_eq!(spec.fetch_spec.as_deref(), Some(fetch), "{raw:?}");
            assert_eq!(spec.save_spec.as_deref(), Some(save), "{raw:?}");
        }
    }

    // npm/npm-package-arg e63b9418 lib/npa.js fromFile uses specUrl.pathname
    // for the home marker even when the file URL has extra leading slashes.
    #[cfg(unix)]
    #[test]
    fn extra_slashes_can_be_cancelled_before_the_home_marker() {
        let base = Path::new("/test/a/b");
        let home = npa("file:~/pkg", base).unwrap();
        for raw in ["file:////../~/pkg", "file://///../../~/pkg"] {
            let spec = npa(raw, base).unwrap();
            assert_eq!(spec.fetch_spec, home.fetch_spec, "{raw}");
            assert_eq!(spec.save_spec, home.save_spec, "{raw}");
        }
        for raw in [
            "file://///../~/pkg",
            "file:////./~/pkg",
            "file:////~/foo/../pkg",
        ] {
            let spec = npa(raw, base).unwrap();
            assert_eq!(spec.fetch_spec.as_deref(), Some("/~/pkg"), "{raw}");
            assert_eq!(spec.save_spec.as_deref(), Some("file:/~/pkg"), "{raw}");
        }
    }

    // npm/npm-package-arg e63b9418 test/basic.js file:~/ and file:/~/ variants.
    #[cfg(unix)]
    #[test]
    fn dot_segments_are_removed_before_expanding_home() {
        let base = Path::new("/test/a/b");
        for (raw, fetch, save) in [
            ("file:~/../lib", "/test/a/b/lib", "file:lib"),
            ("file:~/../..", "/test/a", "file:.."),
            ("file:~/sub/../../pkg", "/test/a/b/pkg", "file:pkg"),
            ("file:/~/../pkg", "/pkg", "file:/pkg"),
        ] {
            let spec = npa(raw, base).unwrap();
            assert_eq!(spec.fetch_spec.as_deref(), Some(fetch), "{raw}");
            assert_eq!(spec.save_spec.as_deref(), Some(save), "{raw}");
        }
        let plain = npa("file:~/pkg", base).unwrap();
        for raw in [
            "file:../~/pkg",
            "file:foo/../~/pkg",
            "file:~/../~/pkg",
            "file:/tmp/../~/pkg",
        ] {
            let spec = npa(raw, base).unwrap();
            assert_eq!(spec.fetch_spec, plain.fetch_spec, "{raw}");
            assert_eq!(spec.save_spec, plain.save_spec, "{raw}");
        }
    }

    // npm/npm-package-arg e63b9418 lib/npa.js fromFile: the save spec
    // uses specUrl.pathname, while fetchSpec uses path.resolve.
    #[cfg(unix)]
    #[test]
    fn home_urls_remove_dot_segments_before_collapsing_empty_segments() {
        let base = Path::new("/test/a/b");
        for (raw, fetch, save) in [
            ("file:~/one//../two", "one/two", "file:~/one/two"),
            ("file:~/one///../two", "one/two", "file:~/one//two"),
            ("file:~/one//./two/", "one/two", "file:~/one//two/"),
            ("file:~/one//..", "one", "file:~/one/"),
            ("file:~/one//../..", "", "file:~/"),
            ("file:~/one//../../pkg", "pkg", "file:~/pkg"),
            ("file:~/one///.", "one", "file:~/one///"),
        ] {
            let spec = npa(raw, base).unwrap();
            let plain = npa(&format!("file:~/{fetch}"), base).unwrap();
            assert_eq!(spec.fetch_spec, plain.fetch_spec, "{raw}");
            assert_eq!(spec.save_spec.as_deref(), Some(save), "{raw}");
        }
    }

    // npm/npm-package-arg e63b9418 fromFile preserves repeated slashes
    // in saveSpec. Native fetch paths intentionally keep a doubled
    // separator after "~" from selecting a different filesystem root.
    #[cfg(unix)]
    #[test]
    fn doubled_home_separator_preserves_the_saved_url_and_home_root() {
        let base = Path::new("/test/a/b");
        let ordinary = npa("file:~/pkg", base).unwrap();
        for raw in ["file:~//pkg", "file:~/part/..//pkg", "file:/~//pkg"] {
            let spec = npa(raw, base).unwrap();
            assert_eq!(spec.fetch_spec, ordinary.fetch_spec, "{raw}");
            assert_eq!(spec.save_spec.as_deref(), Some("file:~//pkg"), "{raw}");
        }
    }

    // npm/npm-package-arg e63b9418 lib/npa.js fromFile saveSpec cleanup.
    #[cfg(unix)]
    #[test]
    fn literal_backslashes_change_only_the_saved_file_spec() {
        let base = Path::new("/test");
        for (raw, fetch, save) in [
            (r"file:\\pkg.tgz", r"/test/\\pkg.tgz", "file:/pkg.tgz"),
            (r"file:\\\pkg.tgz", r"/test/\\\pkg.tgz", "file://pkg.tgz"),
            (r"file:/\pkg.tgz", r"/\pkg.tgz", "file:/pkg.tgz"),
            (r"file:/\\pkg.tgz", r"/\\pkg.tgz", "file://pkg.tgz"),
        ] {
            let spec = npa(raw, base).unwrap();
            assert_eq!(spec.fetch_spec.as_deref(), Some(fetch), "{raw}");
            assert_eq!(spec.save_spec.as_deref(), Some(save), "{raw}");
        }
    }

    // Extend npm/npm-package-arg e63b9418 test/basic.js:395-401.
    #[test]
    fn scp_shorthand_excludes_javascript_line_terminators_in_the_path() {
        let base = Path::new(".");
        let arg = "not-git@hostname.com:some/repo";
        let parsed = npa(arg, base).unwrap();
        assert_eq!(parsed.kind, Kind::Git);
        assert_eq!(parsed.name, None);
        assert_eq!(parsed.fetch_spec.as_deref(), Some(arg));
        for sep in ['\r', '\n', '\u{2028}', '\u{2029}'] {
            let input = format!("not-git@hostname.com:some{sep}repo");
            let err = npa(&input, base).unwrap_err();
            assert_eq!(err.code, "EINVALIDTAGNAME");
        }
        for sep in [' ', '\u{85}'] {
            let input = format!("not-git@hostname.com:some{sep}repo");
            assert_eq!(npa(&input, base).unwrap().kind, Kind::Git);
        }
    }

    // Extend npm/npm-package-arg e63b9418 test/basic.js:678-683.
    #[test]
    fn display_uses_the_first_nonempty_spec() {
        let mut result = npa("./x/y", Path::new(".")).unwrap();
        for (save, fetch, expected) in [
            (Some("save"), Some("fetch"), "save"),
            (Some(""), Some("fetch"), "fetch"),
            (Some(""), Some(""), "./x/y"),
            (None, Some("fetch"), "fetch"),
            (Some(""), None, "./x/y"),
        ] {
            result.save_spec = save.map(String::from);
            result.fetch_spec = fetch.map(String::from);
            assert_eq!(result.to_string(), expected);
        }
    }

    // npm/npm-package-arg e63b9418 test/basic.js:799 mocks a failing URL
    // constructor. Inject the failure at the native path resolution step.
    #[test]
    fn invalid_file_url() {
        let mut spec = npa("file:./test", Path::new(".")).unwrap();
        let err = from_file_with(&mut spec, Path::new("."), |_| {
            Err(std::io::Error::other("something went wrong"))
        })
        .unwrap_err();
        assert_eq!(err.code, "EINVALIDFILE");
        assert_eq!(err.message, "Invalid file: URL, must comply with RFC 8089");
    }

    // npm/npm-package-arg e63b9418 test/basic.js:694-698 and lib/npa.js:27,91.
    #[test]
    fn result_reuse_compares_the_original_directory_spelling() {
        use std::borrow::Cow;

        let parsed = npa("./foo", Path::new("./here")).unwrap();
        for base in [None, Some(Path::new("")), Some(Path::new("./here"))] {
            assert!(matches!(parsed.reparse(base).unwrap(), Cow::Borrowed(_)));
        }
        for dir in ["./there", "./here/"] {
            let base = Path::new(dir);
            let result = parsed.reparse(Some(base)).unwrap();
            assert!(matches!(result, Cow::Owned(_)));
            assert_eq!(result.as_ref(), &npa("./foo", base).unwrap());
            let saved = result.base.as_deref().unwrap();
            assert_eq!(saved.as_os_str(), base.as_os_str());
        }
        let cwd = std::env::current_dir().unwrap();
        let implicit = npa("./foo", Path::new("")).unwrap();
        assert_eq!(implicit, npa("./foo", &cwd).unwrap());
    }

    #[test]
    fn resolve_treats_only_the_empty_name_as_absent() {
        let base = Path::new(".");
        for (spec, kind) in [
            ("1.0.0", Kind::Version),
            ("^1", Kind::Range),
            ("latest", Kind::Tag),
            ("npm:foo@^1", Kind::Alias),
            ("", Kind::Range),
        ] {
            let result = resolve(Some(""), spec, base).unwrap();
            assert_eq!(result, resolve(None, spec, base).unwrap());
            assert_eq!(result.kind, kind);
            assert_eq!(result.raw, spec);
            assert_eq!(result.raw_spec, spec);
            assert_eq!(result.name, None);
        }
        let tag = resolve(Some(""), "bad tag", base).unwrap_err();
        assert_eq!(tag.code, "EINVALIDTAGNAME");
        assert_eq!(tag, resolve(None, "bad tag", base).unwrap_err());
        let name = resolve(Some(" "), "1.0.0", base).unwrap_err();
        assert_eq!(name.code, "EINVALIDPACKAGENAME");
    }
}

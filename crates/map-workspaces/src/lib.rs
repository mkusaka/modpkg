//! Port of @npmcli/map-workspaces/lib/index.js. See LICENSE.md.
use globset::{GlobBuilder, GlobMatcher};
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
        .backslash_escape(false)
        .build()
        .map(|g| g.compile_matcher())
        .map_err(|e| error("EWORKSPACESCONFIG", e.to_string()))
}

#[derive(Default)]
struct Patterns {
    patterns: Vec<GlobMatcher>,
    negated: Vec<GlobMatcher>,
}

fn append_negated_patterns(items: &[Value]) -> Result<Patterns, Error> {
    let mut negated = Vec::<GlobMatcher>::new();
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
            .trim_matches('/')
            .replace('\\', "/");
        if negate {
            negated.push(compile(&pattern)?);
        } else {
            negated.retain(|n| !n.is_match(&pattern));
            positive.push(pattern);
        }
    }
    positive.retain(|p| !negated.iter().any(|n| n.is_match(p)));
    Ok(Patterns {
        patterns: positive
            .iter()
            .map(|p| compile(p))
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
    let patterns = get_patterns(packages.get("").unwrap_or(&Value::Null))?;
    let mut results = IndexMap::new();
    for pattern in patterns.patterns {
        for (key, pkg) in packages {
            if key.split('/').any(|s| s == "node_modules")
                || patterns.negated.iter().any(|n| n.is_match(key))
                || !pattern.is_match(key)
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
    if pkg.is_null() {
        return Err(error("EMAPWORKSPACESPKG", "mapWorkspaces missing pkg info"));
    }
    let mut patterns = get_patterns(pkg)?;
    if patterns.patterns.is_empty() {
        return Ok(Workspaces::new());
    }
    for p in ignore {
        patterns.negated.push(compile(p)?);
    }
    let mut matches = Vec::new();
    for entry in WalkDir::new(cwd)
        .into_iter()
        .filter_entry(|entry| entry.depth() == 0 || entry.file_name() != "node_modules")
    {
        let entry = entry.map_err(|e| error("EIO", e.to_string()))?;
        if !entry.file_type().is_dir() {
            continue;
        }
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
        if !patterns.negated.iter().any(|n| n.is_match(&key))
            && patterns.patterns.iter().any(|p| p.is_match(&key))
        {
            matches.push((key, entry.into_path()));
        }
    }
    matches.sort_by_cached_key(|(key, _)| key.to_lowercase());
    let mut seen = IndexMap::<String, IndexSet<PathBuf>>::new();
    for pattern in patterns.patterns {
        for (key, path) in &matches {
            if !pattern.is_match(key) {
                continue;
            }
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
            let bytes = match fs::read(&manifest) {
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
            let pkg = serde_json::from_slice(&bytes)
                .map_err(|e| error("EJSONPARSE", format!("{}: {e}", manifest.display())))?;
            seen.entry(get_package_name(&pkg, path))
                .or_default()
                .insert(path.clone());
        }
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

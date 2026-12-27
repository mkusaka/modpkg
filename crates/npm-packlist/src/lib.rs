//! Directory package selection from npm-packlist/lib/index.js.
mod bundles;
pub use bundles::check_bundle_overrides;
use globset::{GlobBuilder, GlobMatcher};
use ignore::gitignore::{Gitignore, GitignoreBuilder};
use serde_json::Value;
use std::{
    collections::HashMap,
    io,
    path::{Path, PathBuf},
};
use walkdir::WalkDir;

fn normalized(s: &str) -> String {
    s.replace('\\', "/")
        .trim_start_matches("./")
        .trim_matches('/')
        .to_owned()
}

pub fn bins(pkg: &Value) -> Vec<String> {
    match &pkg["bin"] {
        Value::String(s) => vec![normalized(s)],
        Value::Array(a) => a.iter().filter_map(Value::as_str).map(normalized).collect(),
        Value::Object(m) => m
            .values()
            .filter_map(Value::as_str)
            .map(normalized)
            .collect(),
        _ => vec![],
    }
}

fn mandatory(key: &str) -> bool {
    if key == "package.json" {
        return true;
    }
    if key.contains('/') || key.ends_with(['~', '$']) {
        return false;
    }
    matches!(
        key.split('.')
            .next()
            .unwrap_or_default()
            .to_ascii_lowercase()
            .as_str(),
        "readme" | "license" | "licence" | "copying"
    )
}

fn excluded(key: &str) -> bool {
    let lower = key.to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "package-lock.json"
            | "npm-shrinkwrap.json"
            | "pnpm-lock.yaml"
            | "yarn.lock"
            | "bun.lockb"
            | "bun.lock"
            | ".npm-extension.cjs"
            | ".npm-extension.mjs"
            | ".lock-wscript"
            | "build/config.gypi"
    ) || lower.starts_with(".wafpickle-")
        || lower.starts_with("archived-packages/")
    {
        return true;
    }
    lower.split('/').any(|s| {
        matches!(
            s,
            ".git"
                | ".svn"
                | ".hg"
                | "cvs"
                | "node_modules"
                | ".npmrc"
                | "npm-debug.log"
                | ".ds_store"
        ) || s.starts_with("._")
            || s.ends_with(".orig")
            || s.starts_with('.') && s.ends_with(".swp")
            || s.contains('*')
    })
}

fn matches(path: &str, matcher: &GlobMatcher) -> bool {
    Path::new(path)
        .ancestors()
        .take_while(|p| !p.as_os_str().is_empty())
        .any(|p| matcher.is_match(p))
}

fn ignore_path(dir: &Path) -> io::Result<Option<PathBuf>> {
    for filename in [".npmignore", ".gitignore"] {
        let path = dir.join(filename);
        if path.is_symlink() {
            return Err(io::Error::other("refusing symlinked ignore file"));
        }
        if !path.try_exists()? {
            continue;
        }
        return Ok(Some(path));
    }
    Ok(None)
}

fn ignore_for(dir: &Path) -> io::Result<Option<Gitignore>> {
    if let Some(path) = ignore_path(dir)? {
        let mut builder = GitignoreBuilder::new(dir);
        if let Some(err) = builder.add(path) {
            return Err(io::Error::other(err));
        }
        return builder.build().map(Some).map_err(io::Error::other);
    }
    Ok(None)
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
    let mut builder = GitignoreBuilder::new(root);
    if let Some(prefix) = workspace_prefix {
        let prefix = prefix.canonicalize()?;
        let absolute = root.canonicalize()?;
        let rel = absolute
            .strip_prefix(&prefix)
            .map_err(|_| io::Error::other("workspace outside project"))?;
        let mut ancestor = prefix;
        for part in rel.components() {
            if let Some(path) = ignore_path(&ancestor)?
                && let Some(e) = builder.add(path)
            {
                return Err(io::Error::other(e));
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
        if let Some(e) = builder.add(file) {
            return Err(io::Error::other(e));
        }
    }
    let global = builder.build().map_err(io::Error::other)?;
    let mut result = walk(root, pkg, Some(&global))?;
    bundles::gather(root, pkg, &mut result)?;
    result.sort_by_cached_key(|key| {
        let path = Path::new(key);
        (
            path.extension().unwrap_or_default().to_ascii_lowercase(),
            path.file_name().unwrap_or_default().to_ascii_lowercase(),
            key.clone(),
        )
    });
    result.dedup();
    Ok(result)
}

fn walk(root: &Path, pkg: &Value, global: Option<&Gitignore>) -> io::Result<Vec<String>> {
    let mut required = bins(pkg);
    for key in ["main", "browser"] {
        if let Some(path) = pkg[key].as_str() {
            required.push(normalized(path));
        }
    }
    let patches: Vec<_> = pkg["patchedDependencies"]
        .as_object()
        .into_iter()
        .flat_map(|m| m.values())
        .filter_map(Value::as_str)
        .map(normalized)
        .collect();
    let whitelist = pkg["files"].as_array();
    let mut rules = vec![];
    if let Some(files) = whitelist {
        for entry in files {
            let value = entry
                .as_str()
                .ok_or_else(|| io::Error::other("invalid files entry"))?;
            let pattern = normalized(value.trim_start_matches('!'));
            if !pattern.is_empty() {
                // npm-packlist v11 treats malformed globs as matching nothing.
                if let Ok(glob) = GlobBuilder::new(&pattern).literal_separator(true).build() {
                    rules.push((glob.compile_matcher(), !value.starts_with('!')));
                }
            }
        }
    }
    let mut ignores = HashMap::<PathBuf, Gitignore>::new();
    let mut result = Vec::new();
    let entries = WalkDir::new(root)
        .follow_links(false)
        .into_iter()
        .filter_entry(|e| {
            e.depth() == 0
                || !matches!(
                    e.file_name().to_str(),
                    Some(".git" | ".svn" | ".hg" | "CVS" | "node_modules")
                )
        });
    for entry in entries {
        let entry = entry?;
        let path = entry.path();
        if entry.file_type().is_dir() {
            if (entry.depth() > 0 || whitelist.is_none())
                && let Some(rules) = ignore_for(path)?
            {
                ignores.insert(path.into(), rules);
            }
            continue;
        }
        if !entry.file_type().is_file() {
            continue;
        }
        let relative = path.strip_prefix(root).map_err(io::Error::other)?;
        let key = relative
            .to_str()
            .ok_or_else(|| io::Error::other("invalid UTF-8 path"))?
            .replace(std::path::MAIN_SEPARATOR, "/");
        if excluded(&key) || patches.contains(&key) {
            continue;
        }
        let mut included = whitelist.is_none();
        let global_excluded =
            global.is_some_and(|g| g.matched_path_or_any_parents(path, false).is_ignore());
        for (matcher, allow) in &rules {
            if matches(&key, matcher) {
                included = *allow;
            }
        }
        let ignore_file = matches!(
            entry.file_name().to_str(),
            Some(".npmignore" | ".gitignore")
        );
        // The root files list can explicitly include an ignore file. Nested
        // ignores are applied in their own directories after the files list.
        let mut ignore_file_allowed = whitelist.is_some() && entry.depth() == 1;
        if included {
            if whitelist.is_none() && global_excluded {
                included = false
            }
            for dir in path.ancestors().skip(1) {
                if let Some(ignore) = ignores.get(dir) {
                    let rule = ignore.matched_path_or_any_parents(path, false);
                    if !rule.is_none() {
                        included = rule.is_whitelist();
                        ignore_file_allowed = included;
                        break;
                    }
                }
                if dir == root {
                    break;
                }
            }
        }
        if ignore_file && !ignore_file_allowed {
            continue;
        }
        if included || mandatory(&key) || required.contains(&key) {
            result.push(key);
        }
    }
    Ok(result)
}

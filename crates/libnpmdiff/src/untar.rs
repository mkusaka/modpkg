//! Local tarball.js / untar.js. Never execute package scripts for comparisons.
use modpkg_map_workspaces::PathPattern;
use modpkg_npm_package_arg::{Kind, npa};
use modpkg_package_json::PackageJson;
use std::{collections::HashMap, fs, path::Path};

#[derive(PartialEq, Eq)]
pub struct File {
    pub mode: String,
    pub data: Vec<u8>,
}
#[derive(Default)]
pub struct Source {
    pub name: Option<String>,
    pub version: String,
    pub files: Vec<String>,
    pub refs: HashMap<String, File>,
}

#[cfg(test)]
pub fn read(raw: &str, cwd: &Path, files: &[String]) -> Result<Source, String> {
    read_with(raw, cwd, files, &|_, _| {
        Err("unexpected registry request".into())
    })
}

fn strip_dot(path: &str) -> &str {
    path.strip_prefix("./")
        .or_else(|| path.strip_prefix('.'))
        .unwrap_or(path)
}

fn normalize_filter(raw: &str) -> String {
    // normalizeMatch replaces each run of backslashes with one slash.
    if !raw.contains('\\') {
        return strip_dot(raw).to_owned();
    }
    let mut path = String::with_capacity(raw.len());
    let mut previous = false;
    for ch in raw.chars() {
        if ch == '\\' {
            if !previous {
                path.push('/');
            }
        } else {
            path.push(ch);
        }
        previous = ch == '\\';
    }
    strip_dot(&path).to_owned()
}

pub fn read_with(
    raw: &str,
    cwd: &Path,
    files: &[String],
    fetch: &impl Fn(&str, &str) -> Result<crate::RegistryTarball, String>,
) -> Result<Source, String> {
    let spec = npa(raw, cwd).map_err(|e| e.to_string())?;
    let mut filters = Vec::with_capacity(files.len());
    for name in files {
        let pattern = normalize_filter(name);
        let glob = PathPattern::new(&pattern).map_err(|e| e.to_string())?;
        filters.push((pattern, glob));
    }
    let include = |raw: &str| {
        // untar.js compares the original path against {package/,}pattern
        // before dropping the first component for the displayed key.
        let path = strip_dot(raw);
        let package = path.strip_prefix("package/");
        filters.is_empty()
            || filters.iter().any(|(pattern, glob)| {
                let matches = |s: &str| s.starts_with(pattern) || glob.is_match(s);
                matches(path)
                    || package.is_some_and(matches)
                    || pattern.starts_with('*')
                        && !pattern.contains('/')
                        && path.rsplit('/').next().is_some_and(|s| glob.is_match(s))
            })
    };
    // Trust only an explicitly named registry spec. This is the Rust
    // equivalent of npm's _from check, performed before resolving a URL.
    let spec = spec.sub_spec.as_deref().unwrap_or(&spec);
    if spec.registry == Some(true) && matches!(spec.kind, Kind::Version | Kind::Range | Kind::Tag) {
        let name = spec
            .name
            .as_deref()
            .ok_or("EUSAGE: expected a named registry package")?;
        let fetched = fetch(name, &spec.raw_spec)?;
        let source = crate::archive::read_from(&fetched.bytes[..], include)
            .map_err(|e| format!("EDIFFUNTAR: {e}"))?;
        if source.name.as_deref() != Some(name) || source.version != fetched.version {
            return Err(
                "EMANIFESTMISMATCH: downloaded tarball does not match registry metadata".into(),
            );
        }
        return Ok(source);
    }
    let path = Path::new(spec.fetch_spec.as_deref().ok_or("Missing diff path")?);
    let root = match spec.kind {
        Kind::Directory => path.canonicalize().map_err(|e| e.to_string())?,
        Kind::File => {
            if !path.symlink_metadata().is_ok_and(|m| m.is_file()) {
                return Err("Expected regular tarball file".into());
            }
            return crate::archive::read(path, include).map_err(|e| format!("EDIFFUNTAR: {e}"));
        }
        _ => {
            return Err(
                "ENOTSUP: expected a local directory, tarball or named registry package".into(),
            );
        }
    };
    if !root
        .join("package.json")
        .symlink_metadata()
        .is_ok_and(|m| m.is_file())
    {
        return Err("Expected regular package.json in diff source".into());
    }
    let pkg = PackageJson::load(&root)?.content;
    let mut source = Source {
        name: pkg["name"].as_str().map(str::to_owned),
        version: pkg["version"].as_str().unwrap_or("undefined").into(),
        files: vec![],
        refs: HashMap::new(),
    };
    let bins = modpkg_npm_packlist::bins(&pkg);
    let mut paths = modpkg_npm_packlist::packlist(&root, &pkg).map_err(|e| e.to_string())?;
    if installed(path) {
        // Installed contents use directory order, not packlist's
        // extension-based ordering. Do not run prepare or include peers.
        paths.retain(|name| !name.starts_with("node_modules/"));
        paths.sort();
    }
    for name in paths {
        if !filters.is_empty() && !include(&format!("package/{name}")) {
            continue;
        }
        let path = root.join(&name);
        if name.chars().any(char::is_control)
            || !path.symlink_metadata().is_ok_and(|m| m.is_file())
            || !path.canonicalize().is_ok_and(|p| p.starts_with(&root))
        {
            return Err("EDIFFUNTAR: invalid diff input".into());
        }
        let executable = bins.contains(&name);
        #[cfg(unix)]
        let executable = {
            use std::os::unix::fs::PermissionsExt;
            executable
                || path
                    .metadata()
                    .map_err(|e| e.to_string())?
                    .permissions()
                    .mode()
                    & 0o111
                    != 0
        };
        let mode = if executable { "100755" } else { "100644" };
        let data = fs::read(path).map_err(|e| e.to_string())?;
        source.refs.insert(
            name.clone(),
            File {
                mode: mode.into(),
                data,
            },
        );
        source.files.push(name);
    }
    Ok(source)
}

fn installed(path: &Path) -> bool {
    let Some(mut parent) = path.parent() else {
        return false;
    };
    if parent
        .file_name()
        .is_some_and(|name| name.to_string_lossy().starts_with('@'))
    {
        let Some(grandparent) = parent.parent() else {
            return false;
        };
        parent = grandparent;
    }
    parent.ends_with("node_modules")
}

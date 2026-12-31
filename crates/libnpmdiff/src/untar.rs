//! Local tarball.js / untar.js. Never execute package scripts for comparisons.
use modpkg_map_workspaces::PathPattern;
use modpkg_npm_package_arg::{Kind, npa};
use modpkg_package_json::PackageJson;
use std::{collections::HashMap, fs, io, path::Path};

#[derive(PartialEq, Eq)]
pub struct File {
    pub mode: String,
    pub data: Vec<u8>,
}
#[derive(Default)]
pub struct Source {
    pub name: Option<String>,
    pub version: String,
    pub version_is_string: bool,
    pub files: Vec<String>,
    pub refs: HashMap<String, File>,
}

impl Source {
    pub(super) fn set_manifest(&mut self, pkg: &serde_json::Value) -> Result<(), String> {
        self.name = pkg["name"].as_str().map(str::to_owned);
        // The patch header interpolates manifest.version. Preserve the
        // original type separately for registry identity validation.
        self.version = PackageJson::version_key(pkg)?.into_owned();
        self.version_is_string = pkg["version"].is_string();
        Ok(())
    }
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

pub(super) fn bin_error(error: String) -> String {
    if error.starts_with(r#"The "path" argument must be of type string."#) {
        format!("ERR_INVALID_ARG_TYPE: {error}")
    } else {
        error
    }
}

// FileFetcher opens the requested tarball. DirFetcher opens its
// package.json, even if the directory itself is missing.
fn local_error(path: &Path, error: io::Error, manifest: bool) -> String {
    let (code, detail) = match error.kind() {
        io::ErrorKind::IsADirectory => ("EISDIR", "illegal operation on a directory, read".into()),
        io::ErrorKind::NotFound | io::ErrorKind::NotADirectory => {
            let (code, reason) = if error.kind() == io::ErrorKind::NotFound {
                ("ENOENT", "no such file or directory")
            } else {
                ("ENOTDIR", "not a directory")
            };
            let mut path = std::path::absolute(path).unwrap_or_else(|_| path.to_owned());
            if manifest {
                path.push("package.json");
            }
            (code, format!("{reason}, open '{}'", path.display()))
        }
        _ => return error.to_string(),
    };
    if manifest {
        format!("{code}: Could not read package.json: Error: {code}: {detail}")
    } else {
        format!("{code}: {detail}")
    }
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
        // The package/ arm of {package/,} collapses a following slash.
        // Keep the original spelling for folderMatch and the bare arm.
        let glob = PathPattern::new(pattern.trim_start_matches('/')).map_err(|e| e.to_string())?;
        // A parent segment can cancel the package/ arm itself, as in
        // {package/,}../package/lib/*.js. Compile that arm in full only
        // for parent patterns. No filesystem path is resolved here.
        let prefixed = pattern
            .split('/')
            .any(|part| part == "..")
            .then(|| PathPattern::new(&format!("package/{pattern}")))
            .transpose()
            .map_err(|e| e.to_string())?;
        filters.push((pattern, glob, prefixed));
    }
    let include = |raw: &str| {
        // untar.js compares the original path against {package/,}pattern
        // before dropping the first component for the displayed key.
        let path = strip_dot(raw);
        let package = path.strip_prefix("package/");
        filters.is_empty()
            || filters.iter().any(|(pattern, glob, prefixed)| {
                let match_base = pattern.starts_with('*');
                if let Some(arm) = prefixed
                    && !pattern.ends_with('/')
                    && (arm.is_match(path) || match_base && arm.matches_basename(path))
                {
                    return true;
                }
                // A trailing slash requires a directory in minimatch.
                // Literal folders still select descendants via folderMatch.
                let matches = |s: &str| {
                    s.starts_with(pattern) || !pattern.ends_with('/') && glob.is_match(s)
                };
                if pattern.starts_with('/') {
                    return package.is_some_and(matches);
                }
                matches(path)
                    || package.is_some_and(matches)
                    || match_base && glob.matches_basename(path)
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
            .map_err(crate::archive::diagnostic)?;
        if source.name.as_deref() != Some(name)
            || !source.version_is_string
            || source.version != fetched.version
        {
            return Err(
                "EMANIFESTMISMATCH: downloaded tarball does not match registry metadata".into(),
            );
        }
        return Ok(source);
    }
    let path = Path::new(spec.fetch_spec.as_deref().ok_or("Missing diff path")?);
    let manifest_error = |e| local_error(path, e, true);
    let root = match spec.kind {
        Kind::Directory => path.canonicalize().map_err(manifest_error)?,
        Kind::File => {
            let file_error = |e| local_error(path, e, false);
            let meta = path.symlink_metadata().map_err(file_error)?;
            if meta.is_dir() {
                return Err(file_error(io::ErrorKind::IsADirectory.into()));
            }
            if !meta.is_file() {
                return Err("Expected regular tarball file".into());
            }
            return crate::archive::read(path, include);
        }
        _ => {
            return Err(
                "ENOTSUP: expected a local directory, tarball or named registry package".into(),
            );
        }
    };
    let meta = root
        .join("package.json")
        .symlink_metadata()
        .map_err(manifest_error)?;
    if meta.is_dir() {
        return Err(manifest_error(io::ErrorKind::IsADirectory.into()));
    }
    if !meta.is_file() {
        return Err("Expected regular package.json in diff source".into());
    }
    let mut manifest = PackageJson::load_for_normalize(&root)?;
    // tarball.js tests relative(where, resolved), so a shared
    // node_modules ancestor does not mark a sibling as installed.
    let in_modules = match modules_parent(path) {
        Some(dir) => std::path::absolute(cwd).is_ok_and(|base| !base.starts_with(dir)),
        None => false,
    };
    // A directory goes through DirFetcher, which strips project-local
    // patches from the packed manifest. Installed copies bypass DirFetcher.
    // Render before bin normalization, then restore the declaration so the
    // packlist still excludes the referenced files.
    let mut packed_manifest = None;
    if !in_modules
        && include("package/package.json")
        && let Some(patches) = manifest
            .content
            .as_object_mut()
            .and_then(|fields| fields.shift_remove("patchedDependencies"))
    {
        packed_manifest = Some(manifest.render_for_pack()?.into_bytes());
        manifest.content["patchedDependencies"] = patches;
    }
    manifest
        .normalize_steps(&["binDir"], None)
        .map_err(bin_error)?;
    let mut pkg = manifest.content;
    let mut source = Source::default();
    source.set_manifest(&pkg)?;
    // nodeModulesTarball uses installed-package-contents, so the publish
    // whitelist must not hide generated files. Retain packlist's ignore
    // and link protections, including the whitelist for linked workspaces.
    if in_modules
        && modules_parent(&root).is_some()
        && let Some(fields) = pkg.as_object_mut()
    {
        fields.shift_remove("files");
    }
    let mut paths = modpkg_npm_packlist::packlist(&root, &pkg).map_err(|e| e.to_string())?;
    if in_modules {
        paths.retain(|name| !name.starts_with("node_modules/"));
        // node-tar appends each directory's sorted children to the queue.
        // At the same depth, compare components rather than separator bytes.
        let depth = |s: &str| s.bytes().filter(|&b| b == b'/').count();
        paths.sort_unstable_by(|a, b| {
            depth(a)
                .cmp(&depth(b))
                .then_with(|| a.split('/').cmp(b.split('/')))
        });
    }
    for name in paths {
        if !filters.is_empty() && !include(&format!("package/{name}")) {
            continue;
        }
        let path = root.join(&name);
        let Ok(meta) = path.symlink_metadata() else {
            return Err("EDIFFUNTAR: invalid diff input".into());
        };
        if name.chars().any(char::is_control)
            || !meta.is_file()
            || !path.canonicalize().is_ok_and(|p| p.starts_with(&root))
        {
            return Err("EDIFFUNTAR: invalid diff input".into());
        }
        #[cfg(unix)]
        let mut mode = modpkg_pacote::dir::portable_file_mode(&meta);
        #[cfg(not(unix))]
        let mut mode = 0o644;
        // node-tar calls the filter with job.path, before adding the
        // package/ header prefix. Only the reported mode changes here.
        if modpkg_pacote::dir::is_package_bin(&pkg, &name) {
            mode |= 0o111;
        }
        let data = if name == "package.json"
            && let Some(bytes) = packed_manifest.take()
        {
            bytes
        } else {
            fs::read(path).map_err(|e| e.to_string())?
        };
        source.refs.insert(
            name.clone(),
            File {
                mode: format!("100{mode:o}"),
                data,
            },
        );
        source.files.push(name);
    }
    Ok(source)
}

fn modules_parent(path: &Path) -> Option<&Path> {
    let mut parent = path.parent()?;
    if parent
        .file_name()
        .is_some_and(|name| name.to_string_lossy().starts_with('@'))
    {
        parent = parent.parent()?;
    }
    parent.ends_with("node_modules").then_some(parent)
}

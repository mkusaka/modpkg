//! In-project gzip tarballs, adapted from pacote/lib/file.js.
use modpkg_npm_package_arg::{Kind, resolve};
use modpkg_ssri::{Integrity, from_data};
use serde_json::Value;
use std::{
    fs,
    io::{self, Error, ErrorKind},
    path::{Component, Path, PathBuf},
};

fn local_path(root: &Path, raw: &str) -> io::Result<(PathBuf, String)> {
    let invalid = || {
        Error::new(
            ErrorKind::InvalidInput,
            "EINVALIDFILE: expected a regular in-project .tgz or .tar.gz file",
        )
    };
    let input = raw.strip_prefix("file:").unwrap_or(raw);
    let suffix = input.to_ascii_lowercase();
    if !suffix.ends_with(".tgz") && !suffix.ends_with(".tar.gz")
        || input.contains(':')
        || cfg!(unix) && input.contains('\\')
    {
        return Err(invalid());
    }
    let root = root.canonicalize()?;
    let mut path = root.clone();
    for component in Path::new(input).components() {
        match component {
            Component::CurDir => continue,
            Component::Normal(name) if name != "~" => path.push(name),
            _ => return Err(invalid()),
        }
    }
    for path in path.ancestors().take_while(|p| *p != root) {
        if path.symlink_metadata()?.is_symlink() {
            return Err(invalid());
        }
    }
    let canonical = path.canonicalize()?;
    if !canonical.starts_with(&root) || !canonical.is_file() {
        return Err(invalid());
    }
    let relative = path
        .strip_prefix(&root)
        .map_err(|_| invalid())?
        .to_str()
        .ok_or_else(invalid)?
        .replace('\\', "/");
    Ok((canonical, format!("file:{relative}")))
}

/// Read locked bytes and verify them before extraction.
pub fn tarball(root: &Path, raw: &str, sri: &str) -> io::Result<Vec<u8>> {
    let key = Integrity::parse(sri)?;
    let (path, _) = local_path(root, raw)?;
    let bytes = fs::read(path)?;
    key.check_data(&bytes)?;
    Ok(bytes)
}

/// Read the manifest through the same extractor used at reification, including
/// entry validation and unpacked-size checks. Never trust embedded lock fields.
pub fn manifest(root: &Path, raw: &str) -> Result<Value, String> {
    let (path, resolved) = local_path(root, raw).map_err(|e| e.to_string())?;
    let bytes = fs::read(path).map_err(|e| e.to_string())?;
    manifest_from_bytes(root, &bytes, &resolved)
}
pub(crate) fn manifest_from_bytes(
    root: &Path,
    bytes: &[u8],
    resolved: &str,
) -> Result<Value, String> {
    let temp = tempfile::tempdir().map_err(|e| e.to_string())?;
    super::extract(bytes, temp.path()).map_err(|e| format!("ETAR: {e}"))?;
    let mut manifest = modpkg_package_json::PackageJson::load(temp.path())?;
    manifest.normalize()?;
    let mut pkg = manifest.content;
    let name = pkg["name"].as_str().ok_or("missing tarball package name")?;
    let version = pkg["version"]
        .as_str()
        .ok_or("missing tarball package version")?;
    if resolve(Some(name), version, root)
        .map_err(|e| e.to_string())?
        .kind
        != Kind::Version
    {
        return Err("EINVALIDVERSION: invalid tarball package version".into());
    }
    let map = pkg.as_object_mut().ok_or("invalid package manifest")?;
    for key in [
        "link",
        "inBundle",
        "dev",
        "devOptional",
        "optional",
        "peer",
        "extraneous",
    ] {
        map.shift_remove(key);
    }
    pkg["resolved"] = resolved.into();
    pkg["integrity"] = from_data(bytes, "sha512")
        .map_err(|e| e.to_string())?
        .to_string()
        .into();
    Ok(pkg)
}

/// FileFetcher.extract applies executable bits to local tarball bins even
/// when the caller disabled bin linking. Never chmod a preexisting file.
pub fn extract(data: &[u8], dest: &Path) -> io::Result<()> {
    #[cfg(not(unix))]
    return super::extract(data, dest);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let files = super::extract_files(data, dest)?;
        if !files.contains(Path::new("package.json")) {
            return Err(Error::new(ErrorKind::InvalidData, "missing package.json"));
        }
        let mut pkg = modpkg_package_json::PackageJson::load(dest).map_err(Error::other)?;
        pkg.normalize().map_err(Error::other)?;
        if let Some(bins) = pkg.content["bin"].as_object() {
            for relative in bins.values().filter_map(Value::as_str) {
                let path = Path::new(relative);
                if !files.contains(path) {
                    continue;
                }
                let Ok(file) = fs::File::open(dest.join(path)) else {
                    continue;
                };
                if let Ok(meta) = file.metadata() {
                    let mode = meta.permissions().mode() & 0o777;
                    if mode & 0o111 != 0o111 {
                        let _ = file.set_permissions(fs::Permissions::from_mode(mode | 0o111));
                    }
                }
            }
        }
        Ok(())
    }
}

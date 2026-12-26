use serde_json::Value;
use std::{
    io,
    path::{Path, PathBuf},
};

fn parent(path: &Path) -> io::Result<&Path> {
    path.parent()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "invalid package location"))
}

pub fn get_node_modules(path: &Path) -> io::Result<&Path> {
    let parent_dir = parent(path)?;
    let nm = if parent_dir.ends_with("node_modules") {
        parent_dir
    } else {
        parent(parent_dir)?
    };
    if !nm.ends_with("node_modules") {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "expected node_modules package",
        ));
    }
    Ok(nm)
}

pub fn get_prefix(path: &Path) -> io::Result<&Path> {
    parent(get_node_modules(path)?)
}

pub fn bin_target(path: &Path, top: bool) -> io::Result<PathBuf> {
    if !top {
        return Ok(get_node_modules(path)?.join(".bin"));
    }
    let prefix = get_prefix(path)?;
    if cfg!(windows) {
        Ok(prefix.into())
    } else {
        Ok(parent(prefix)?.join("bin"))
    }
}

pub(crate) fn shims(dest: &Path) -> Vec<PathBuf> {
    let mut result = vec![dest.to_owned()];
    if cfg!(windows) {
        for ext in [".cmd", ".ps1"] {
            let mut name = dest.as_os_str().to_owned();
            name.push(ext);
            result.push(name.into());
        }
    }
    result
}

pub fn get_paths(path: &Path, pkg: &Value, top: bool, global: bool) -> io::Result<Vec<PathBuf>> {
    if top && !global {
        return Ok(vec![]);
    }
    let target = bin_target(path, top)?;
    let mut result: Vec<_> = crate::normalize::bins(pkg)
        .into_iter()
        .flat_map(|(key, _)| shims(&target.join(key)))
        .collect();
    // Legacy man paths are returned for uninstall only.
    if top
        && !cfg!(windows)
        && let Some(man) = pkg["man"].as_array()
    {
        let root = parent(get_prefix(path)?)?.join("share/man");
        let mut pages = Vec::new();
        for value in man {
            let Some(base) = value.as_str().and_then(|s| s.rsplit('/').next()) else {
                return Ok(result);
            };
            let name = base.strip_suffix(".gz").unwrap_or(base);
            let Some((stem, section)) = name.rsplit_once('.') else {
                return Ok(result);
            };
            if stem.is_empty() || section.is_empty() || !section.bytes().all(|c| c.is_ascii_digit())
            {
                return Ok(result);
            }
            pages.push(root.join(format!("man{section}")).join(base));
        }
        result.extend(pages);
    }
    Ok(result)
}

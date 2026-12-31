//! Local packages and bin discovery, corresponding to lib/file-exists.js
//! and lib/index.js. All directory packages are explicit user inputs.
use super::{bins, local_bin, self_bin};
use modpkg_npm_package_arg::{Kind, npa};
use modpkg_package_json::PackageJson;
use serde_json::Value;
use std::{
    fs,
    path::{Path, PathBuf},
};

pub(super) fn local_file_exists(dir: &Path, name: &str, root: &Path) -> Option<PathBuf> {
    for ancestor in dir.ancestors() {
        if let Some(file) = local_bin(&ancestor.join("node_modules"), name) {
            return Some(file);
        }
        if ancestor == root {
            break;
        }
    }
    None
}

pub(super) fn path(root: &Path, raw: &str) -> Option<PathBuf> {
    let spec = npa(raw, root).ok()?;
    // libnpmexec replaces every directory request with its fetchSpec.
    // A package alias changes neither the command nor the cache identity.
    // Keep rejecting empty file: selectors, including named ones.
    if spec.kind != Kind::Directory || spec.raw_spec == "file:" {
        return None;
    }
    spec.fetch_spec.map(PathBuf::from)
}

pub(super) fn manifest(dir: &Path) -> Result<Value, String> {
    let mut package = PackageJson::load_for_normalize(dir)?;
    package.normalize()?;
    Ok(package.content)
}

pub(super) struct Directory {
    pub omitted: bool,
    pub root: PathBuf,
    pub pkg: Value,
}

impl Directory {
    pub fn open(dir: PathBuf) -> Result<Self, String> {
        if !dir
            .join("package.json")
            .symlink_metadata()
            .is_ok_and(|meta| meta.is_file())
        {
            return Err(
                "ENOENT: expected a regular package.json in the requested directory".into(),
            );
        }
        let pkg = manifest(&dir)?;
        Ok(Self {
            omitted: false,
            root: dir,
            pkg,
        })
    }

    pub fn command(&self, name: &str) -> Result<Option<PathBuf>, String> {
        self_bin(&self.root, &self.pkg, name)
    }

    /// Only --call needs shell-visible names. Create temporary wrappers
    /// outside the source and do not chmod, rewrite or link source files.
    pub fn expose(&self, dir: &Path) -> Result<(), String> {
        for (name, file) in bins(&self.pkg) {
            if !self.root.join(file).is_file() {
                continue;
            }
            let Some(cmd) = self.command(&name)? else {
                continue;
            };
            let cmd = super::run_script::command(
                &cmd,
                true,
                &mut modpkg_run_script::RunOptions::default(),
            )?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let shim = dir.join(name);
                if shim.exists() {
                    continue;
                }
                fs::write(&shim, format!("#!/bin/sh\nexec {cmd} \"$@\"\n"))
                    .map_err(|e| e.to_string())?;
                fs::set_permissions(shim, fs::Permissions::from_mode(0o700))
                    .map_err(|e| e.to_string())?;
            }
            #[cfg(windows)]
            {
                let shim = dir.join(format!("{name}.cmd"));
                if !shim.exists() {
                    fs::write(shim, format!("@echo off\r\n{cmd} %*\r\n"))
                        .map_err(|e| e.to_string())?;
                }
            }
        }
        Ok(())
    }
}

/// A tag is a remote selection, even when there is an installed package of
/// the same name. Only substitute the local version after comparing sources.
pub fn installed_tag(
    root: &Path,
    raw: &str,
    resolve: impl FnOnce(&str, &str) -> Result<Value, String>,
) -> Result<Option<String>, String> {
    let Ok(spec) = npa(raw, root) else {
        return Ok(None);
    };
    let Some(name) = spec.name.filter(|_| spec.kind == Kind::Tag) else {
        return Ok(None);
    };
    let Ok((modules, pkg)) = super::installed(root, &name) else {
        return Ok(None);
    };
    let Some(dir) = modules.parent() else {
        return Ok(None);
    };
    let Ok(tree) = modpkg_arborist::Arborist::new(dir).load_actual() else {
        return Ok(None);
    };
    let Some(node) = tree.inventory.get(&format!("node_modules/{name}")) else {
        return Ok(None);
    };
    let Some(url) = node.package["resolved"].as_str() else {
        return Ok(None);
    };
    let remote = resolve(&name, &spec.raw_spec)?;
    let Some(version) = pkg["version"].as_str().and_then(modpkg_node_semver::valid) else {
        return Ok(None);
    };
    Ok(
        (remote["name"] == name && remote["version"] == version && remote["resolved"] == url)
            .then(|| format!("{name}@{version}")),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn missing_root_and_bounded_walk() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let dir = root.join("b/c");
        fs::create_dir_all(&dir).unwrap();
        assert!(
            local_file_exists(&dir, "nonexistent-libnpmexec-test-bin", Path::new("a")).is_none()
        );
        let bin = root.join("node_modules/.bin");
        fs::create_dir_all(&bin).unwrap();
        fs::write(bin.join("foo"), "").unwrap();
        assert_eq!(local_file_exists(&dir, "foo", root), Some(bin.join("foo")));
        assert!(local_file_exists(&dir, "foo", &root.join("b")).is_none());
    }
}

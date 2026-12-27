//! No-change branch of lib/diff.js. All ambiguous cases use staged reification.
use crate::{Arborist, ReifyOptions, Tree};
use modpkg_bin_links::{bin_target, bins};
use serde_json::Value;
use std::{collections::HashSet, fs, path::Path};

/// npm drops empty dependency maps from the lock, even if the archive
/// contains them. Other types and nonempty maps must still compare exactly.
pub(crate) fn same_declarations(a: &Value, b: &Value) -> bool {
    fn empty(v: &Value) -> bool {
        v.is_null() || v.as_object().is_some_and(|m| m.is_empty())
    }
    a == b || (empty(a) && empty(b))
}

impl Arborist {
    pub(crate) fn unchanged(&self, ideal: &Tree, options: ReifyOptions) -> bool {
        self.is_current(ideal, options) == Some(true)
    }

    fn is_current(&self, ideal: &Tree, options: ReifyOptions) -> Option<bool> {
        let root = self.path.canonicalize().ok()?;
        let modules = root.join("node_modules");
        if !modules.symlink_metadata().ok()?.is_dir() {
            return None;
        }
        let hidden = modules.join(".package-lock.json");
        // An existing empty tree may lack a hidden lock. Preserve unrelated files
        // only when the actual inventory is also empty and no bin links remain.
        if ideal.inventory.iter().len() == 1
            && hidden
                .symlink_metadata()
                .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
        {
            return Some(
                self.load_actual().ok()?.inventory.iter().len() == 1
                    && modules
                        .join(".bin")
                        .symlink_metadata()
                        .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound),
            );
        }
        let metadata = hidden.symlink_metadata().ok()?;
        if !metadata.is_file() {
            return None;
        }
        let stamp = metadata.modified().ok()?;
        let cached: Value = serde_json::from_slice(&fs::read(hidden).ok()?).ok()?;
        // Resolved URLs, integrity and flags must agree independently of what
        // installed package.json files claim about their provenance.
        if cached["packages"] != ideal.hidden_lockfile().ok()?["packages"]
            || cached["lockfileVersion"] != 3
        {
            return None;
        }
        let actual = self.load_actual().ok()?;
        if actual.inventory.iter().len() != ideal.inventory.iter().len() {
            return None;
        }
        let mut expected = HashSet::new();
        let mut bin_dirs = HashSet::from([modules.join(".bin")]);
        for (loc, node) in ideal.inventory.iter() {
            if loc.is_empty() {
                continue;
            }
            let installed = actual.inventory.get(loc)?;
            let path = root.join(loc);
            if node.target.is_some()
                || installed.target.is_some()
                || !installed.errors.is_empty()
                || path.canonicalize().ok()? != path
                || path
                    .join("package.json")
                    .symlink_metadata()
                    .ok()?
                    .modified()
                    .ok()?
                    > stamp
                || installed.package_name() != node.package_name()
                || installed.version != node.version
            {
                return None;
            }
            for key in [
                "dependencies",
                "optionalDependencies",
                "peerDependencies",
                "peerDependenciesMeta",
            ] {
                if !same_declarations(&installed.package[key], &node.package[key]) {
                    return None;
                }
            }
            if options.strict_allow_scripts
                && !options.ignore_scripts
                && (["preinstall", "install", "postinstall"]
                    .iter()
                    .any(|event| installed.package["scripts"][event].is_string())
                    || path.join("binding.gyp").exists())
            {
                return None;
            }
            let nested = path.join("node_modules");
            if let Ok(meta) = nested.symlink_metadata() {
                if !meta.is_dir() {
                    return None;
                }
                bin_dirs.insert(nested.join(".bin"));
            }
            if options.no_bin_links {
                continue;
            }
            let dir = bin_target(&path, false).ok()?;
            let links = bins(&installed.package);
            if links != bins(&node.package) {
                return None;
            }
            for (name, source) in links {
                let dest = dir.join(name);
                let source = path.join(source);
                if !valid_link(&source, &dest) {
                    return None;
                }
                expected.insert(dest);
            }
        }
        for bin in bin_dirs {
            if let Ok(meta) = bin.symlink_metadata() {
                if !meta.is_dir() {
                    return None;
                }
                for entry in fs::read_dir(bin).ok()? {
                    if !expected.contains(&entry.ok()?.path()) {
                        return None;
                    }
                }
            }
        }
        Some(true)
    }
}

#[cfg(unix)]
fn valid_link(source: &Path, dest: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    source
        .symlink_metadata()
        .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        && source.canonicalize().is_ok_and(|p| p == source)
        && dest.is_symlink()
        && dest.canonicalize().is_ok_and(|p| p == source)
}

// Until Windows shim content is compared, regenerate it through bin-links.
#[cfg(not(unix))]
fn valid_link(_: &Path, _: &Path) -> bool {
    false
}

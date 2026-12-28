//! Disk and request initialization from lib/arborist/build-ideal-tree.js.
//! Explicit edits affect only the in-memory tree. The caller controls saving.
use crate::{Arborist, Edge, Error, Tree};
use modpkg_npm_package_arg::npa;
use serde_json::{json, Value};
use std::{fs, io};

impl Arborist {
    /// Start from a package lock when present, otherwise reuse valid installed
    /// nodes. As with build_ideal_tree_at, the caller resolves package metadata.
    pub fn build_ideal_tree_from_disk(
        &self,
        add: &[String],
        fetch: impl FnMut(&Edge) -> Result<Value, Error>,
    ) -> Result<Tree, Error> {
        let _loading = crate::timing::start_load_trees();
        let root = self.path.join("package.json");
        let mut manifest = match root.symlink_metadata() {
            Ok(meta) if meta.is_file() => super::reify::read_manifest(&self.path)?,
            Ok(_) => return Err(Error::new("EINVALIDLOCATION", root.display().to_string())),
            Err(e) if e.kind() == io::ErrorKind::NotFound => json!({}),
            Err(e) => return Err(Error::new("EIO", e.to_string())),
        };
        if !manifest.is_object() {
            return Err(Error::new("EJSONPARSE", "Expected a package object"));
        }
        let lock = self.path.join("package-lock.json");
        let base = match fs::symlink_metadata(&lock) {
            Ok(meta) if meta.is_file() => self.load_virtual_for_install()?,
            Ok(_) => return Err(Error::new("EINVALIDLOCATION", lock.display().to_string())),
            Err(e) if e.kind() == io::ErrorKind::NotFound => self.load_actual()?,
            Err(e) => return Err(Error::new("EIO", e.to_string())),
        };
        // npm measures request preparation even for an ordinary install
        // with no explicit additions or removals.
        let preparing = crate::timing::start_user_requests();
        let mut requests = indexmap::IndexSet::new();
        let sections = [
            "optionalDependencies",
            "dependencies",
            "devDependencies",
            "peerDependencies",
        ];
        for name in &self.removals {
            let spec = npa(name, &self.path).map_err(|e| Error::new(e.code, e.message))?;
            if spec.name.as_ref() != Some(name) {
                let hint = spec.name.as_deref().unwrap_or("<pkg>");
                return Err(Error::new(
                    "ERMARGS",
                    format!(
                        "Remove arguments must only contain package names, eg:\n    npm rm {hint}"
                    ),
                ));
            }
            for section in sections {
                if let Some(deps) = manifest.get_mut(section).and_then(Value::as_object_mut) {
                    deps.remove(name);
                }
            }
            requests.insert(name.clone());
        }
        let mut updates = Vec::new();
        for raw in add {
            let spec = npa(raw, &self.path).map_err(|e| Error::new(e.code, e.message))?;
            let (name, request) = if spec.kind == modpkg_npm_package_arg::Kind::Directory {
                if self.locked_directories.is_some() && !self.allow_root_directories {
                    return Err(self.directory_error());
                }
                let relative = self.directory_argument(&spec.raw_spec)?;
                let (target, pkg) = self.local_package(&relative)?;
                let name = pkg["name"]
                    .as_str()
                    .ok_or_else(|| Error::new("EINVALIDPACKAGEDATA", raw))?;
                (name.to_owned(), format!("file:{target}"))
            } else {
                let name = spec
                    .name
                    .filter(|_| spec.registry == Some(true))
                    .ok_or_else(|| Error::new("ENOTSUP", "Expected a named registry request"))?;
                (name, spec.raw_spec)
            };
            let section = sections
                .into_iter()
                .find(|s| manifest[*s].get(&name).is_some())
                .unwrap_or("dependencies");
            if manifest[section].is_null() {
                manifest[section] = json!({});
            }
            let deps = manifest[section]
                .as_object_mut()
                .ok_or_else(|| Error::new("EINVALIDPACKAGETYPE", section))?;
            if raw != &name || !deps.contains_key(&name) {
                deps.insert(name.clone(), Value::String(request));
            }
            requests.insert(name.clone());
            updates.push(name);
        }
        drop(preparing);
        let mut tree = self.build_ideal_tree_at(manifest, Some(&base), &updates, fetch)?;
        tree.explicit_requests = requests;
        Ok(tree)
    }
}

impl Arborist {
    /// Seed an ordinary install from unpinned registry packages when neither
    /// a public nor a hidden lock exists. Never use installed package metadata
    /// as authority to fetch an archive, read a local path or run a script.
    pub fn unlocked_install_base(&self) -> Result<Option<Tree>, Error> {
        let modules = self.path.join("node_modules");
        if self.linked
            || self.install_strategy != crate::InstallStrategy::Hoisted
            || !modules.symlink_metadata().is_ok_and(|m| m.is_dir())
            || !modules
                .join(".package-lock.json")
                .symlink_metadata()
                .is_err_and(|e| e.kind() == io::ErrorKind::NotFound)
        {
            return Ok(None);
        }
        let mut actual = self.load_actual_force()?;
        let members = actual
            .root()
            .map(super::workspace_modules::workspace_paths)
            .unwrap_or_default();
        super::workspace_modules::check(&self.path, &members)?;
        let mut excluded = vec![];
        for (location, node) in actual.inventory.iter() {
            if location.is_empty() {
                continue;
            }
            let manifest = &node.package;
            if node.target.is_some()
                || !node.errors.is_empty()
                || node.version.is_none()
                || (!location.starts_with("node_modules/")
                    && super::workspace_modules::split(location, &members).is_none())
                || node.name != node.package_name()
                || [
                    "_resolved",
                    "resolved",
                    "_integrity",
                    "integrity",
                    "link",
                    "patched",
                    "inBundle",
                    "scripts",
                    "hasInstallScript",
                    "bin",
                    "bundleDependencies",
                    "bundledDependencies",
                ]
                .iter()
                .any(|k| manifest.get(*k).is_some())
                || manifest["directories"]["bin"].is_string()
                || actual.registry_package_names(node).as_slice() != [node.name.as_str()]
                || node.edges_out.values().any(|edge| {
                    !modpkg_npm_package_arg::resolve(Some(&edge.name), &edge.spec, &self.path)
                        .is_ok_and(|s| s.registry == Some(true))
                })
                || !self
                    .path
                    .join(location)
                    .join("binding.gyp")
                    .symlink_metadata()
                    .is_err_and(|e| e.kind() == io::ErrorKind::NotFound)
            {
                excluded.push(location.to_owned());
            }
        }
        for location in excluded {
            actual.inventory.delete(&location);
        }
        if actual.inventory.iter().len() == 1 {
            return Ok(None);
        }
        actual.reload_edges()?;
        Ok(Some(actual))
    }
}

impl Arborist {
    /// Global installs model the prefix as a synthetic project. Never import
    /// its workspace selection or use its yarn.lock to choose versions.
    pub fn new_global(
        path: impl AsRef<std::path::Path>,
        workspaces: &[String],
    ) -> Result<Self, Error> {
        if !workspaces.is_empty() {
            return Err(Error::new(
                "EUSAGE",
                "Cannot operate on workspaces in global mode",
            ));
        }
        let mut arb = Self::new(path)
            .with_install_strategy(crate::InstallStrategy::Shallow)
            .with_yarn_hints(false)
            .with_global_scripts();
        arb.global_install = true;
        Ok(arb)
    }

    /// Plan registry updates from the actual global tree without writing to
    /// the prefix. Only direct children can be explicitly updated. A named
    /// update reuses valid nested versions but still repairs invalid edges.
    pub fn build_global_update(
        &self,
        names: &[String],
        fetch: impl FnMut(&Edge) -> Result<Value, Error>,
    ) -> Result<Tree, Error> {
        let preparing = crate::timing::start_user_requests();
        for name in names {
            let spec = npa(name, &self.path).map_err(|e| Error::new(e.code, e.message))?;
            if spec.name.as_ref() != Some(name) {
                let hint = spec.name.as_deref().unwrap_or("<pkg>");
                return Err(Error::new(
                    "EUPDATEARGS",
                    format!("Update arguments must only contain package names: {hint}"),
                ));
            }
        }

        let mut root = json!({"dependencies":{}});
        let mut updates = Vec::new();
        let actual = match self.path.canonicalize() {
            Ok(_) => Some(self.load_global_actual(|_| true)?),
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            Err(e) => return Err(Error::new("EIO", e.to_string())),
        };
        if let Some(tree) = &actual {
            for (location, node) in tree.inventory.iter() {
                let top = format!("node_modules/{}", node.name);
                if location != top || !node.errors.is_empty() {
                    continue;
                }
                if let Some(target) = &node.target {
                    root["dependencies"][&node.name] = format!("file:{target}").into();
                } else {
                    root["dependencies"][&node.name] = "*".into();
                    if names.contains(&node.name) {
                        updates.push(node.name.clone());
                    }
                }
            }
        }

        drop(preparing);
        let arb = Self::new_global(&self.path, &[])?
            .with_locked_directories(actual.as_ref())
            .with_legacy_peer_deps(self.legacy_peer_deps)
            .with_strict_peer_deps(self.strict_peer_deps)
            .with_force_peer_deps(self.force_peer_deps)
            .with_prefer_dedupe(self.prefer_dedupe);
        let seed = actual.as_ref().filter(|_| !names.is_empty());
        arb.build_ideal_tree_at(root, seed, &updates, fetch)
    }
}

#[cfg(test)]
mod global_tests {
    use super::*;
    use crate::InstallStrategy::{Hoisted, Shallow};

    #[test]
    fn global_install_strategy() {
        let global = Arborist::new_global(".", &[]).unwrap();
        assert_eq!(global.install_strategy, Shallow);
        let local = Arborist::new(".");
        assert_eq!(local.install_strategy, Hoisted);
        let explicit = local.with_install_strategy(Hoisted);
        assert_eq!(explicit.install_strategy, Hoisted);
    }
}

/// The requested entry point may be a symlink to the actual project.
/// Keep its metadata outside the installable inventory, whose locations
/// must always be relative to the real project root.
#[derive(Debug)]
pub struct IdealProject {
    path: std::path::PathBuf,
    realpath: std::path::PathBuf,
    link: Option<crate::Node>,
    tree: Tree,
}

impl IdealProject {
    pub fn path(&self) -> &std::path::Path {
        &self.path
    }

    pub fn realpath(&self) -> &std::path::Path {
        &self.realpath
    }

    pub fn root_link(&self) -> Option<&crate::Node> {
        self.link.as_ref()
    }

    pub fn tree(&self) -> &Tree {
        &self.tree
    }

    pub(super) fn from_tree(
        path: std::path::PathBuf,
        realpath: std::path::PathBuf,
        tree: Tree,
    ) -> Result<Self, Error> {
        let link = if path == realpath {
            None
        } else {
            let location = crate::relpath::relpath(&realpath, &path);
            let root = tree.root().ok_or_else(|| Error::new("ENOENT", "No root"))?;
            let mut node = crate::Node::new(&location, root.package.clone())?;
            node.target = Some(String::new());
            node.edges_out.clear();
            let parent = path.parent().expect("link has a parent");
            let target = crate::relpath::relpath(parent, &realpath);
            node.package["resolved"] = format!("file:{target}").into();
            Some(node)
        };
        Ok(Self {
            path,
            realpath,
            link,
            tree,
        })
    }

    pub fn printable(&self) -> Value {
        let target = self.tree.printable(&self.realpath);
        let Some(link) = self.root_link() else {
            return target;
        };
        json!({
            "name":link.name,
            "location":link.location,
            "isProjectRoot":true,
            "path":self.path.to_string_lossy().replace('\\', "/"),
            "realpath":self.realpath.to_string_lossy().replace('\\', "/"),
            "resolved":link.package["resolved"],
            "target":target
        })
    }
}

impl Arborist {
    pub(super) fn project_paths(&self) -> Result<(std::path::PathBuf, std::path::PathBuf), Error> {
        let io_error = |e: io::Error| Error::new("EIO", e.to_string());
        let absolute = std::path::absolute(&self.path).map_err(io_error)?;
        let realpath = absolute.canonicalize().map_err(io_error)?;
        let path = if absolute.is_symlink() {
            let invalid = || Error::new("EINVALIDLOCATION", "Invalid project link");
            let parent = absolute.parent().ok_or_else(invalid)?;
            let name = absolute.file_name().ok_or_else(invalid)?;
            parent.canonicalize().map_err(io_error)?.join(name)
        } else {
            realpath.clone()
        };
        Ok((path, realpath))
    }

    /// Reuse an ideal tree for the same project during one operation.
    /// As with load_virtual_cached the caller invalidates the slot after
    /// manifest or configuration changes.
    pub fn build_ideal_tree_cached<'a>(
        &self,
        slot: &'a mut Option<IdealProject>,
        fetch: impl FnMut(&Edge) -> Result<Value, Error>,
    ) -> Result<&'a IdealProject, Error> {
        let (path, realpath) = self.project_paths()?;
        if slot
            .as_ref()
            .is_none_or(|old| old.path != path || old.realpath != realpath)
        {
            let tree = self.build_ideal_tree_from_disk(&[], fetch)?;
            *slot = Some(IdealProject::from_tree(path, realpath, tree)?);
        }
        Ok(slot.as_ref().expect("initialized ideal tree"))
    }
}

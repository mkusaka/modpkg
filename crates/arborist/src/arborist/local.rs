//! Local link targets for a single project. Never extract archives through a link.
use crate::{Arborist, EdgeType, Error, Inventory, Node};
use serde_json::Value;
use std::{
    fs,
    path::{Component, Path, PathBuf},
};

impl Arborist {
    fn local_path(&self, spec: &str) -> Result<(String, PathBuf), Error> {
        let raw = spec.strip_prefix("file:").unwrap_or(spec);
        let invalid = || Error::new("EINVALIDLOCATION", spec);
        if raw.is_empty() || raw.contains(['\\', ':', '\0']) || raw.starts_with('/') {
            return Err(invalid());
        }
        let mut relative = PathBuf::new();
        for component in Path::new(raw).components() {
            match component {
                Component::CurDir => continue,
                Component::Normal(part) => {
                    let text = part.to_str().ok_or_else(invalid)?;
                    if text.starts_with('.')
                        || text.ends_with(['.', ' '])
                        || text.eq_ignore_ascii_case("node_modules")
                    {
                        return Err(invalid());
                    }
                    relative.push(part);
                }
                _ => return Err(invalid()),
            }
        }
        if relative.as_os_str().is_empty() {
            return Err(invalid());
        }
        let root = self
            .path
            .canonicalize()
            .map_err(|e| Error::new("EIO", e.to_string()))?;
        let path = root.join(&relative);
        if path.canonicalize().map_err(|_| invalid())? != path {
            return Err(invalid());
        }
        Ok((relative.to_string_lossy().replace('\\', "/"), path))
    }

    pub(super) fn validate_tarball(&self, spec: &str) -> Result<(), Error> {
        let (_, path) = self.local_path(spec)?;
        if !is_tarball(spec) || !path.symlink_metadata().is_ok_and(|m| m.is_file()) {
            return Err(Error::new("EINVALIDLOCATION", spec));
        }
        Ok(())
    }

    /// Return a canonical project-relative target plus the manifest on disk.
    pub fn local_package(&self, spec: &str) -> Result<(String, Value), Error> {
        let (relative, path) = self.local_path(spec)?;
        let invalid = || Error::new("EINVALIDLOCATION", spec);
        let manifest = path.join("package.json");
        if !manifest.symlink_metadata().is_ok_and(|m| m.is_file()) {
            return Err(invalid());
        }
        let bytes = fs::read(manifest).map_err(|e| Error::new("EIO", e.to_string()))?;
        let pkg: Value =
            serde_json::from_slice(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes))
                .map_err(|e| Error::new("EJSONPARSE", e.to_string()))?;
        if !pkg.is_object() {
            return Err(Error::new("EINVALIDPACKAGEDATA", spec));
        }
        Ok((relative, pkg))
    }

    pub(super) fn load_local_nodes(&self, root: &mut Node) -> Result<Inventory, Error> {
        let mut locals = Inventory::default();
        if self.legacy_peer_deps {
            root.ignore_peers();
        }
        if !root.package["workspaces"].is_null() {
            let workspaces = modpkg_map_workspaces::map_workspaces(&root.package, &self.path, &[])
                .map_err(|e| Error::new(e.code, e.message))?;
            root.load_workspaces(workspaces, &self.path)?;
        }
        for edge in root.edges_out.values() {
            if edge.kind != EdgeType::Workspace
                && !edge.spec.starts_with("file:")
                && !edge.spec.starts_with("./")
            {
                continue;
            }
            if is_tarball(&edge.spec) && edge.kind != EdgeType::Workspace {
                self.validate_tarball(&edge.spec)?;
                continue;
            }
            let (target, pkg) = self.local_package(&edge.spec)?;
            let location = format!("node_modules/{}", edge.name);
            let mut link = Node::new(&location, pkg.clone())?;
            link.target = Some(target.clone());
            link.edges_out.clear();
            locals.add(Node::new(&target, pkg)?);
            locals.add(link);
        }
        Ok(locals)
    }
}

pub(super) fn link_directory(location: &str, target: &str, stage: &Path) -> Result<(), Error> {
    let dest = stage.join(location);
    fs::create_dir_all(dest.parent().unwrap()).map_err(|e| Error::new("EIO", e.to_string()))?;
    let mut relative = PathBuf::new();
    for _ in location.split('/').skip(1) {
        relative.push("..");
    }
    relative.push(target);
    #[cfg(unix)]
    let result = std::os::unix::fs::symlink(relative, dest);
    #[cfg(windows)]
    let result = std::os::windows::fs::symlink_dir(relative, dest);
    result.map_err(|e| Error::new("EIO", e.to_string()))
}

pub(crate) fn is_tarball(spec: &str) -> bool {
    (spec.starts_with("file:") || spec.starts_with("./"))
        && (spec.ends_with(".tgz") || spec.ends_with(".tar.gz"))
}

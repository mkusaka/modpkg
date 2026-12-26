//! Filesystem traversal for lib/arborist/load-actual.js.
use crate::{Arborist, Error, Inventory, Node, Tree};
use serde_json::{json, Value};
use std::{
    collections::HashSet,
    fs, io,
    path::{Path, PathBuf},
};

fn io_error(err: io::Error) -> Error {
    let code = match err.kind() {
        io::ErrorKind::NotFound => "ENOENT",
        io::ErrorKind::PermissionDenied => "EACCES",
        io::ErrorKind::NotADirectory => "ENOTDIR",
        #[cfg(target_os = "linux")]
        _ if err.raw_os_error() == Some(40) => "ELOOP",
        #[cfg(target_os = "macos")]
        _ if err.raw_os_error() == Some(62) => "ELOOP",
        _ => "EIO",
    };
    Error::new(code, err.to_string())
}

fn load_fs_node(location: &str, dir: &Path) -> Result<Node, Error> {
    let path = dir.join("package.json");
    if path.symlink_metadata().is_ok_and(|m| !m.is_file()) {
        return Err(Error::new("EINVALIDLOCATION", path.display().to_string()));
    }
    let manifest = fs::read(path).map_err(io_error).and_then(|data| {
        serde_json::from_slice::<Value>(data.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&data))
            .map_err(|e| Error::new("EJSONPARSE", e.to_string()))
    });
    match manifest.and_then(|pkg| Node::new(location, pkg)) {
        Ok(node) => Ok(node),
        Err(error) => {
            let mut node = Node::new(location, json!({}))?;
            node.errors.push(error);
            Ok(node)
        }
    }
}

fn children(root: &Path, dir: &Path) -> Result<Vec<PathBuf>, Error> {
    let path = match dir.canonicalize() {
        Ok(path) => path,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(vec![]),
        Err(err) => return Err(io_error(err)),
    };
    if !path.starts_with(root) {
        return Err(Error::new("EINVALIDLOCATION", dir.display().to_string()));
    }
    let mut entries = Vec::new();
    for item in fs::read_dir(dir).map_err(io_error)? {
        let entry = item.map_err(io_error)?;
        let kind = entry.file_type().map_err(io_error)?;
        if (kind.is_dir() || kind.is_symlink())
            && !entry.file_name().to_string_lossy().starts_with('.')
        {
            entries.push(entry.path());
        }
    }
    entries.sort();
    Ok(entries)
}

fn relative(root: &Path, path: &Path) -> Result<String, Error> {
    path.strip_prefix(root)
        .ok()
        .and_then(|relative| relative.to_str())
        .map(|s| s.replace(std::path::MAIN_SEPARATOR, "/"))
        .ok_or_else(|| Error::new("EINVALIDLOCATION", path.display().to_string()))
}

impl Arborist {
    /// Inspect the project subtree. External symlink targets are unsupported.
    pub fn load_actual(&self) -> Result<Tree, Error> {
        let root = self.path.canonicalize().map_err(io_error)?;
        let mut inventory = Inventory::default();
        let mut seen = HashSet::new();
        let mut queue = vec![root.clone()];
        while let Some(path) = queue.pop() {
            let location = relative(&root, &path)?;
            let actual = match path.canonicalize() {
                Ok(real) => real,
                Err(err) => {
                    let mut node = Node::new(&location, json!({}))?;
                    node.errors.push(io_error(err));
                    inventory.add(node);
                    continue;
                }
            };
            let target = relative(&root, &actual)?;
            if location != target {
                let mut link = load_fs_node(&location, &actual)?;
                link.target = Some(target.clone());
                link.edges_out.clear();
                inventory.add(link);
            }
            if !seen.insert(target.clone()) {
                continue;
            }
            let mut node = load_fs_node(&target, &actual)?;
            if target.is_empty() && !node.package["workspaces"].is_null() {
                let workspaces = modpkg_map_workspaces::map_workspaces(&node.package, &root, &[])
                    .map_err(|e| Error::new(e.code, e.message))?;
                queue.extend(workspaces.values().cloned());
                node.load_workspaces(workspaces, &root)?;
            }
            inventory.add(node);
            let mut packages = Vec::new();
            for entry in children(&root, &actual.join("node_modules"))? {
                if entry
                    .file_name()
                    .is_some_and(|s| s.to_string_lossy().starts_with('@'))
                {
                    packages.extend(children(&root, &entry)?);
                } else {
                    packages.push(entry);
                }
            }
            queue.extend(packages.into_iter().rev());
        }
        let original = None;
        let mut tree = Tree {
            legacy_peer_deps: self.legacy_peer_deps,
            overlays: Default::default(),
            inventory,
            original,
        };
        tree.resolve_edges();
        tree.apply_overrides()?;
        if let Ok(lock) = crate::Shrinkwrap::load_hidden(&root, &tree) {
            for (loc, meta) in &lock.packages {
                if loc.is_empty() || meta["link"] == true {
                    continue;
                }
                let node = &mut tree.inventory.nodes[loc];
                for field in ["integrity", "resolved"] {
                    if let Some(value) = meta.get(field) {
                        node.package[field] = value.clone();
                    }
                }
            }
            tree.original = Some(std::sync::Arc::new(lock));
        }
        Ok(tree)
    }
}

impl Tree {
    /// Inspection commands treat workspace directories as root links before
    /// installation. Keep these synthetic nodes out of filesystem diffs.
    pub fn synthesize_workspace_links(&mut self) -> Result<(), Error> {
        let Some(root) = self.root() else {
            return Ok(());
        };
        let mut links = vec![];
        for edge in root
            .edges_out
            .values()
            .filter(|edge| edge.kind == crate::EdgeType::Workspace && edge.to.is_none())
        {
            // Only undeclared workspaces may be intentionally absent. An
            // explicitly declared dependency still needs its installed link.
            if [
                "dependencies",
                "devDependencies",
                "optionalDependencies",
                "peerDependencies",
            ]
            .iter()
            .any(|key| root.package[*key].get(&edge.name).is_some())
            {
                continue;
            }
            let Some(target) = edge
                .spec
                .strip_prefix("file:")
                .and_then(|loc| self.inventory.get(loc))
            else {
                continue;
            };
            let path = format!("node_modules/{}", edge.name);
            let mut link = Node::new(&path, target.package.clone())?;
            link.target = Some(target.location.clone());
            link.edges_out.clear();
            links.push(link);
        }
        if !links.is_empty() {
            for link in links {
                self.inventory.add(link)
            }
            self.resolve_edges();
        }
        Ok(())
    }
}

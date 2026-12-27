//! Construction state for detached Arborist nodes. Paths and initial flags
//! live here only until the owning inventory supplies graph relationships.
use crate::{consistent_resolve::consistent_resolve, Error, Flags, Node, Tree};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

fn folder_name(path: &Path) -> Option<String> {
    let name = path.file_name()?.to_str()?;
    let scope = path.parent()?.file_name().and_then(|s| s.to_str());
    match scope.filter(|s| s.starts_with('@')) {
        Some(scope) => Some(format!("{scope}/{name}")),
        None => Some(name.into()),
    }
}

fn standalone(name: String, package: Value) -> Result<Node, Error> {
    let unnamed = package.get("name").is_none();
    let mut node = Node::new("", package)?;
    node.name = name;
    if unnamed {
        // An implicit name is a property of the directory, not the manifest.
        if let Some(pkg) = node.package.as_object_mut() {
            pkg.shift_remove("name");
        }
    }
    Ok(node)
}

#[derive(Debug)]
pub struct DetachedNode {
    node: Node,
    path: Option<PathBuf>,
    dummy: bool,
}

impl DetachedNode {
    /// Constructor input may be absent or invalid in an exploratory graph.
    /// Node::new and all lockfile and actual-tree loaders stay strict.
    pub fn new(
        path: Option<&Path>,
        realpath: Option<&Path>,
        package: Value,
    ) -> Result<Self, Error> {
        let pkg = if package.is_object() {
            package
        } else {
            json!({})
        };
        let name = path
            .and_then(folder_name)
            .or_else(|| pkg["name"].as_str().map(str::to_owned))
            .or_else(|| realpath.and_then(folder_name))
            .unwrap_or_default();
        let system_root = path.is_some_and(|p| p.has_root() && p.parent().is_none());
        if name.is_empty() && !system_root {
            return Err(Error::new(
                "EINVALIDPACKAGENAME",
                "could not detect node name from path or package",
            ));
        }
        Ok(Self {
            node: standalone(name, pkg)?,
            path: path.map(Path::to_owned),
            dummy: false,
        })
    }

    /// Create a virtual root using the original node's loaded declarations.
    /// Project dev edges survive, while a dependency cannot gain dev edges
    /// merely by becoming the temporary root of a peer group.
    pub fn from_reference(path: &Path, source: &Node) -> Result<Self, Error> {
        let mut root = Self::new(Some(path), None, source.package.clone())?;
        root.node.edges_out.clone_from(&source.edges_out);
        for edge in root.node.edges_out.values_mut() {
            edge.from.clear();
            edge.to = None;
        }
        Ok(root)
    }

    pub fn dummy(path: &Path) -> Result<Self, Error> {
        let mut node = Self::new(Some(path), None, json!({}))?;
        node.dummy = true;
        Ok(node)
    }

    pub fn is_dummy(&self) -> bool {
        self.dummy
    }

    pub fn initial_flags(&self) -> Flags {
        if self.dummy {
            Flags::default()
        } else {
            Flags::RESET
        }
    }

    pub fn node(&self) -> &Node {
        &self.node
    }

    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    pub fn record_error(&mut self, error: Error) {
        self.node.errors.push(error);
    }

    pub fn set_package(&mut self, package: Value) -> Result<(), Error> {
        if !package.is_object() {
            return Err(Error::new(
                "EINVALIDPACKAGEDATA",
                "setting Node.package to non-object",
            ));
        }
        let mut next = standalone(self.node.name.clone(), package)?;
        next.errors = std::mem::take(&mut self.node.errors);
        self.node = next;
        Ok(())
    }

    /// Only an immediate node_modules entry changes the installation name.
    pub fn change_path(&mut self, path: &Path) {
        let normalized = path.to_string_lossy().replace('\\', "/");
        let path = Path::new(&normalized);
        if let Some(name) = folder_name(path) {
            let parent = if name.contains('/') {
                path.parent().and_then(Path::parent)
            } else {
                path.parent()
            };
            let directory = parent.and_then(Path::file_name);
            if directory == Some(std::ffi::OsStr::new("node_modules")) {
                self.node.name = name;
            }
        }
        self.path = Some(path.into());
    }

    /// A child assigned to a link belongs to its physical target. Reject
    /// collisions rather than implicitly replacing a different provider.
    pub fn attach(self, tree: &mut Tree, parent: &str) -> Result<String, Error> {
        let owner = tree
            .inventory
            .get(parent)
            .ok_or_else(|| Error::new("ENOENT", parent))?;
        let owner = owner.target.as_deref().unwrap_or(parent);
        let Some(node) = tree.inventory.get(owner) else {
            return Err(Error::new("EMISSINGTARGET", owner));
        };
        let name = &self.node.name;
        let invalid = name.split('/').any(|s| matches!(s, "." | ".." | ""));
        if self.dummy
            || invalid
            || name.contains(['\\', ':', '\0'])
            || node.target.is_some()
            || !modpkg_validate_npm_package_name::validate(name).valid_for_old_packages
        {
            return Err(Error::new("EINVALIDLOCATION", name));
        }
        let location = if owner.is_empty() {
            format!("node_modules/{name}")
        } else {
            format!("{owner}/node_modules/{name}")
        };
        if tree.inventory.get(&location).is_some() {
            return Err(Error::new("EEXIST", location));
        }
        let mut child = Node::new(&location, self.node.package)?;
        child.errors = self.node.errors;
        tree.inventory.add(child);
        if let Err(error) = tree.reload_edges() {
            tree.inventory.delete(&location);
            tree.reload_edges()?;
            return Err(error);
        }
        Ok(location)
    }
}

impl Node {
    /// Old npm recorded absolute local archive paths with the installation
    /// directory. A relocated checkout must consult its lockfile instead.
    pub(crate) fn legacy_resolved(&self) -> Option<&str> {
        let raw = self.package["_resolved"].as_str()?;
        if raw.is_empty() || self.obsolete_file_url(raw) {
            return None;
        }
        Some(raw)
    }

    fn obsolete_file_url(&self, url: &str) -> bool {
        let from = self.package["_where"].as_str();
        url.starts_with("file:") && from.is_some_and(|s| !s.is_empty())
    }

    pub fn resolved_from(&self, base: &Path) -> Option<String> {
        if let Some(url) = self.package["resolved"].as_str().filter(|s| !s.is_empty()) {
            return Some(url.to_owned());
        }
        self.legacy_resolved()?;
        let url = consistent_resolve(self.package.get("_resolved"), base, None, false)?;
        (!self.obsolete_file_url(&url)).then_some(url)
    }

    pub fn package_integrity(&self) -> Option<&str> {
        self.package["integrity"]
            .as_str()
            .filter(|s| !s.is_empty())
            .or_else(|| self.package["_integrity"].as_str())
    }
}

impl Tree {
    pub fn is_descendant_of(&self, location: &str, ancestor: &Node) -> bool {
        self.ancestry(location)
            .any(|node| std::ptr::eq(node, ancestor))
    }

    pub fn node_depth(&self, location: &str, global: bool) -> Option<usize> {
        let top = self.top_node(location, global)?;
        self.ancestry(location)
            .position(|node| std::ptr::eq(node, top))
    }
}

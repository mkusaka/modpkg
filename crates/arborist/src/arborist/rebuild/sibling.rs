//! Direct rebuild can visit a declared sibling once, through its logical
//! link. Keep the normal actual/virtual inventory and reify root-bound.
use super::super::reify::read_manifest;
use crate::{Arborist, EdgeType, Node, Tree};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

type Siblings = HashMap<String, PathBuf>;

impl Arborist {
    /// Permit a direct rebuild of one caller-selected canonical sibling.
    /// Neither project metadata nor blanket script approval enables this.
    pub fn with_rebuild_sibling(mut self, canonical: PathBuf) -> Self {
        self.rebuild_sibling = Some(canonical);
        self
    }
}

pub(super) fn scan(arb: &Arborist, root: &Path) -> Option<(Tree, Siblings)> {
    let parent = root.parent()?;
    let modules = root.join("node_modules");
    if !modules.symlink_metadata().ok()?.is_dir()
        || !root.join("package.json").symlink_metadata().ok()?.is_file()
    {
        return None;
    }
    let manifest = read_manifest(root).ok()?;
    if manifest.get("overrides").is_some() || manifest.get("workspaces").is_some() {
        return None;
    }
    let project = Node::new("", manifest).ok()?;
    let mut links = Siblings::new();
    for edge in project.edges_out.values() {
        let name = edge.name.as_str();
        if !matches!(edge.kind, EdgeType::Prod | EdgeType::Dev)
            || edge.raw_spec != format!("file:../{name}")
            || !modpkg_validate_npm_package_name::validate(name).valid_for_new_packages
            || name.contains('/')
        {
            continue;
        }
        let path = modules.join(name);
        if !path.is_symlink() {
            continue;
        }
        let sibling = parent.join(name);
        let manifest = sibling.join("package.json");
        if arb.rebuild_sibling.as_ref() != Some(&sibling)
            || sibling == root
            || !sibling.symlink_metadata().ok()?.is_dir()
            || path.canonicalize().ok()? != sibling
            || !manifest.symlink_metadata().ok()?.is_file()
        {
            return None;
        }
        let pkg = read_manifest(&sibling).ok()?;
        if pkg["name"] != name
            || pkg.get("bin").is_some()
            || pkg["directories"].get("bin").is_some()
            || sibling.join("binding.gyp").try_exists().ok()?
        {
            return None;
        }
        links.insert(format!("node_modules/{name}"), sibling);
    }
    if links.is_empty() {
        return None;
    }
    // Reuse the packer's bounded scan: visit only the package at each
    // matching external link, never traverse the sibling's node_modules.
    let tree = arb.load_for_pack(&links).ok()?;
    for (location, target) in &links {
        let node = tree.inventory.get(location)?;
        let edge = tree.root()?.edges_out.get(&node.name)?;
        if node.target.is_some()
            || !node.errors.is_empty()
            || !node.package["bin"].is_null()
            || node.name != node.package_name()
            || edge.to.as_deref() != Some(location.as_str())
            || edge.raw_spec != format!("file:../{}", node.name)
            || edge.spec != edge.raw_spec
            || root.join(location).canonicalize().ok()? != *target
        {
            return None;
        }
    }
    Some((tree, links))
}

//! Read-only loadVirtual.#resolveLinks for ls and query.
use crate::{Arborist, Error, Node, Shrinkwrap, Tree};
use indexmap::IndexMap;
use modpkg_package_json::PackageJson;
use serde_json::Value;
use std::collections::HashSet;

impl Arborist {
    /// Refresh linked members after creating the links. npm retains the
    /// link's package snapshot but resolves its version through the target.
    pub fn load_inspection_tree(
        &self,
        lock: Shrinkwrap,
        manifest: Option<Value>,
    ) -> Result<Tree, Error> {
        // Only the live project can authorize workspace reads. Never join
        // an untrusted lock location or resolved value to the project path.
        let Some(pkg) = manifest
            .as_ref()
            .filter(|pkg| pkg.get("workspaces").is_some())
        else {
            return self.read_virtual(lock, manifest);
        };
        let members = modpkg_map_workspaces::map_workspaces(pkg, &self.path, &[])
            .map_err(|e| Error::new(e.code, e.message))?;
        let mut tree = self.read_virtual(lock, manifest)?;
        let targets: HashSet<_> = tree
            .inventory
            .iter()
            .filter_map(|(_, node)| node.target.as_deref())
            .collect();
        let mut updates = IndexMap::new();
        for path in members.values() {
            let loc = path
                .strip_prefix(&self.path)
                .map_err(|_| Error::new("EINVALIDLOCATION", "workspace outside project"))?
                .to_string_lossy()
                .replace('\\', "/");
            if loc.is_empty()
                || !targets.contains(loc.as_str())
                || path.join("package.json").is_symlink()
            {
                continue;
            }
            let mut pkg =
                PackageJson::load(path).map_err(|e| Error::new("EINVALIDPACKAGEDATA", e))?;
            pkg.normalize()
                .map_err(|e| Error::new("EINVALIDPACKAGEDATA", e))?;
            let node = Node::new(&loc, pkg.content)?;
            updates.insert(loc, node);
        }
        if updates.is_empty() {
            return Ok(tree);
        }
        for link in tree.inventory.nodes.values_mut() {
            if let Some(target) = link.target.as_ref().and_then(|loc| updates.get(loc)) {
                link.version.clone_from(&target.version);
            }
        }
        for node in updates.into_values() {
            tree.inventory.add(node);
        }
        tree.reload_edges()?;
        Ok(tree)
    }
}

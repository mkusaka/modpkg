//! lib/deepest-nesting-target.js. A non-root peer consumer cannot host its peer.
use crate::{case_insensitive_map::normalize, Node, Tree};

fn has_peer(node: &Node, name: &str) -> bool {
    if let Some(edge) = node.edges_out.get(name) {
        return edge.peer();
    }
    let key = normalize(name);
    node.edges_out
        .values()
        .any(|edge| edge.peer() && normalize(&edge.name) == key)
}

impl Tree {
    pub(crate) fn is_global_top(&self, node: &Node) -> bool {
        self.inventory.global_root.is_some()
            && node
                .in_node_modules()
                .and_then(|parent| self.inventory.get(parent))
                .is_some_and(|parent| self.is_project_root(parent))
    }

    // A directory within a package can be an independent filesystem top.
    // Only actual child slots have an npm package parent.
    pub(crate) fn is_top_for_peers(&self, node: &Node) -> bool {
        node.in_node_modules().is_none() || self.is_global_top(node)
    }

    // Workspaces may have another workspace between them and the project
    // root. A literal node_modules split skips that placement candidate.
    // Keep ordinary installed packages on the direct parent lookup path.
    pub(crate) fn placement_parent<'a>(&'a self, node: &'a Node) -> &'a str {
        let loc = &node.location;
        if let Some(parent) = node.in_node_modules() {
            return parent;
        }
        if loc.is_empty() || loc.starts_with("..") {
            return "";
        }
        self.fs_parent_of(loc)
            .map_or("", |parent| parent.location.as_str())
    }

    pub fn deepest_nesting_target(&self, start: &str, name: &str) -> Option<&Node> {
        let mut location = start;
        loop {
            let target = self.inventory.get(location)?;
            if self.is_project_root(target)
                || self.is_global_top(target)
                || (location.starts_with("../") && target.is_top())
                || !has_peer(target, name)
            {
                return Some(target);
            }
            location = self.placement_parent(target);
        }
    }
}

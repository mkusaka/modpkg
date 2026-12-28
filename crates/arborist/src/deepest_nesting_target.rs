//! lib/deepest-nesting-target.js. A non-root peer consumer cannot host its peer.
use crate::{Edge, Node, Tree};

impl Tree {
    pub(crate) fn is_global_top(&self, node: &Node) -> bool {
        self.inventory.global_root.is_some()
            && node.in_node_modules()
                .and_then(|parent| self.inventory.get(parent))
                .is_some_and(|parent| self.is_project_root(parent))
    }

    // Node::is_top handles physical roots. The global prefix belongs to
    // the inventory, so its direct children are also peer-set boundaries.
    pub(crate) fn is_top_for_peers(&self, node: &Node) -> bool {
        node.is_top() || self.is_global_top(node)
    }

    // Workspaces may have another workspace between them and the project
    // root. A literal node_modules split skips that placement candidate.
    // Keep ordinary installed packages on the direct parent lookup path.
    pub(crate) fn placement_parent<'a>(&'a self, node: &'a Node) -> &'a str {
        let loc = &node.location;
        if let Some((parent, _)) = loc.rsplit_once("/node_modules/") {
            return parent;
        }
        if loc.is_empty() || loc.starts_with("node_modules/") || loc.starts_with("..") {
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
                || !target.edges_out.get(name).is_some_and(Edge::peer)
            {
                return Some(target);
            }
            location = self.placement_parent(target);
        }
    }
}

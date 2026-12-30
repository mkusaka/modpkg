//! lib/deepest-nesting-target.js. A non-root peer consumer cannot host its peer.
use crate::{Edge, Node, Tree};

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
        if loc.is_empty() {
            return "";
        }
        self.fs_parent_of(loc)
            .map_or("", |parent| parent.location.as_str())
    }

    pub fn deepest_nesting_target(&self, start: &str, name: &str) -> Option<&Node> {
        // A parent outside the project can itself have filesystem
        // children. Stop at the final resolveParent, not the first "..".
        let mut ancestors = self.ancestry(start);
        let mut target = ancestors.next()?;
        while !self.is_project_root(target)
            && !self.is_global_top(target)
            && target.placement_edge(name).is_some_and(Edge::peer)
        {
            let Some(parent) = ancestors.next() else {
                break;
            };
            target = parent;
        }
        Some(target)
    }
}

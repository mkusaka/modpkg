//! lib/deepest-nesting-target.js. A non-root peer consumer cannot host its peer.
use crate::{Edge, Node, Tree};

impl Tree {
    pub fn deepest_nesting_target(&self, start: &str, name: &str) -> Option<&Node> {
        let mut location = start;
        loop {
            let target = self.inventory.get(location)?;
            if location.is_empty()
                || (location.starts_with("../") && target.is_top())
                || !target.edges_out.get(name).is_some_and(Edge::peer)
            {
                return Some(target);
            }
            location = location
                .rsplit_once("/node_modules/")
                .map_or("", |(parent, _)| parent);
        }
    }
}

//! Ancestor search for hoisted ordinary dependencies in lib/place-dep.js.
use crate::{can_place_dep::child_location, CanPlaceDep, Edge, Error, Node, Placement, Tree};

impl Tree {
    pub fn place_dep(&mut self, edge: &Edge, dep: &Node) -> Result<String, Error> {
        if let Some(to) = edge.to.as_deref().filter(|_| self.edge_valid(edge)) {
            return Ok(to.to_owned());
        }
        let mut best = None;
        let mut parent = edge.from.as_str();
        loop {
            let target = self
                .inventory
                .get(parent)
                .ok_or_else(|| Error::new("ENOENT", parent))?;
            if target.is_top() || !target.edges_out.get(&edge.name).is_some_and(Edge::peer) {
                let action = CanPlaceDep::default().check(self, target, edge, dep);
                if action == Placement::Conflict {
                    break;
                }
                best = Some((child_location(parent, &edge.name), action));
            }
            if target.is_top() {
                break;
            }
            parent = parent
                .rsplit_once("/node_modules/")
                .map_or("", |(loc, _)| loc);
        }
        let (location, action) = best.ok_or_else(|| {
            Error::new(
                "ERESOLVE",
                format!("Cannot place {} from {}", edge.name, edge.from),
            )
        })?;
        if action != Placement::Keep {
            let next = Node::new(&location, dep.package.clone())?;
            self.inventory.add(next);
            self.resolve_edges();
        }
        Ok(location)
    }
}

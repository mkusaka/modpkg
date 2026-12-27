//! Ancestor search for ordinary dependencies in lib/place-dep.js.
use crate::{can_place_dep::child_location, CanPlaceDep, Edge, Error, Node, Placement, Tree};

use crate::InstallStrategy;
use std::collections::HashMap;

/// Index the pending and resolved requests by package name while constructing
/// an ideal tree. Reusing a complete lock never needs to build this index.
#[derive(Default)]
pub(crate) struct Requests(Option<HashMap<String, Vec<String>>>);

impl Requests {
    fn add(&mut self, tree: &mut Tree, next: Node) {
        let location = next.location.clone();
        if tree.inventory.get(&location).is_some() {
            // Replacement can remove outgoing edges and invalidate ordering.
            self.0 = None;
            // An old bundle belongs to the previous tarball, even when the
            // incoming version declares the same dependency range.
            if tree.inventory.nodes[&location]
                .package
                .get("bundleDependencies")
                .is_some()
                || tree.inventory.nodes[&location]
                    .package
                    .get("bundledDependencies")
                    .is_some()
            {
                let prefix = format!("{location}/node_modules/");
                let stale: Vec<_> = tree
                    .inventory
                    .iter()
                    .filter(|(loc, n)| loc.starts_with(&prefix) && n.package["inBundle"] == true)
                    .map(|(loc, _)| loc.to_owned())
                    .collect();
                for old in stale {
                    tree.inventory.delete(&old);
                }
            }
            tree.inventory.add(next);
            tree.resolve_edges();
            return;
        }
        let index = self.0.get_or_insert_with(|| {
            let mut index = HashMap::<String, Vec<String>>::new();
            for (key, node) in tree.inventory.iter() {
                for name in node.edges_out.keys() {
                    index.entry(name.clone()).or_default().push(key.to_owned());
                }
            }
            index
        });
        let name = next.name.clone();
        let outgoing: Vec<_> = next.edges_out.keys().cloned().collect();
        tree.inventory.add(next);

        // Only edges with the inserted name can start resolving to the new
        // location. A nested placement can shadow an existing ancestor.
        if let Some(sources) = index.get(&name) {
            for from in sources {
                if tree.resolve(from, &name).as_deref() != Some(&location) {
                    continue;
                }
                let previous = tree.inventory.nodes[from].edges_out[&name]
                    .to
                    .replace(location.clone());
                if let Some(old) = previous {
                    tree.inventory.nodes[&old]
                        .edges_in
                        .retain(|(source, key)| source != from || key != &name);
                }
                tree.inventory.nodes[&location]
                    .edges_in
                    .push((from.clone(), name.clone()));
            }
        }
        for key in outgoing {
            index.entry(key.clone()).or_default().push(location.clone());
            if let Some(to) = tree.resolve(&location, &key) {
                tree.inventory.nodes[&location].edges_out[&key].to = Some(to.clone());
                tree.inventory.nodes[&to]
                    .edges_in
                    .push((location.clone(), key));
            }
        }
    }
}

impl Tree {
    pub fn place_dep(&mut self, edge: &Edge, dep: &Node) -> Result<String, Error> {
        self.place_dep_with_options(edge, dep, CanPlaceDep::default(), InstallStrategy::Hoisted)
    }

    pub fn place_dep_with_options(
        &mut self,
        edge: &Edge,
        dep: &Node,
        policy: CanPlaceDep,
        strategy: InstallStrategy,
    ) -> Result<String, Error> {
        if let Some(to) = edge
            .to
            .as_deref()
            .filter(|_| !policy.explicit_request && self.edge_valid(edge))
        {
            return Ok(to.to_owned());
        }
        self.place_dep_request(edge, dep, policy, &mut Requests::default(), &[], strategy)
    }

    pub(crate) fn place_dep_request(
        &mut self,
        edge: &Edge,
        dep: &Node,
        policy: CanPlaceDep,
        requests: &mut Requests,
        peer_constraints: &[Edge],
        strategy: InstallStrategy,
    ) -> Result<String, Error> {
        let mut best = None;
        let mut parent = self
            .deepest_nesting_target(&edge.from, &edge.name)
            .ok_or_else(|| Error::new("ENOENT", &edge.from))?
            .location
            .as_str();
        loop {
            let target = self
                .inventory
                .get(parent)
                .ok_or_else(|| Error::new("ENOENT", parent))?;
            if target.is_top() || !target.edges_out.get(&edge.name).is_some_and(Edge::peer) {
                let action = policy.check(self, target, edge, dep);
                if action == Placement::Conflict
                    || (best.is_some()
                        && action == Placement::Ok
                        && self.reserve_optional_peer(target, edge, dep))
                    || peer_constraints.iter().any(|peer| {
                        self.inventory
                            .get(&child_location(parent, &peer.name))
                            .is_some_and(|provider| !provider.dep_valid(&peer.spec))
                    })
                {
                    break;
                }
                best = Some((child_location(parent, &edge.name), action));
                // Test peer targets before applying the depth limit. A peer
                // provider must live alongside its consumer, never inside it.
                if strategy == InstallStrategy::Nested
                    || strategy == InstallStrategy::Shallow && !parent.contains("/node_modules/")
                {
                    break;
                }
            }
            if parent.is_empty() {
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
            // npm links a matching physical ancestor instead of nesting the
            // same dependency cycle indefinitely (a1 -> b1 -> a2 -> b2 -> a1).
            let mut path = location.as_str();
            let mut target = dep.target.as_deref();
            while let Some((ancestor, _)) = path.rsplit_once("/node_modules/") {
                if target.is_some() {
                    break;
                }
                if let Some(node) = self.inventory.get(ancestor).filter(|n| {
                    n.name == dep.name
                        && n.version == dep.version
                        && n.package_name() == dep.package_name()
                }) {
                    if node.target.is_some()
                        || !ancestor.starts_with("node_modules/")
                        || !crate::diff::same_source(&node.package, &dep.package)
                    {
                        return Err(Error::new(
                            "ENOTSUP",
                            format!("Incompatible ancestor link at {location}"),
                        ));
                    }
                    target = Some(ancestor);
                    break;
                }
                path = ancestor;
            }
            let mut next = if let Some(target) = target {
                let source = self
                    .inventory
                    .get(target)
                    .filter(|node| node.target.is_none() && node.location != location)
                    .ok_or_else(|| Error::new("EMISSINGTARGET", target))?;
                let mut link = Node::new(&location, source.package.clone())?;
                link.target = Some(target.to_owned());
                link.edges_out.clear();
                link
            } else {
                Node::new(&location, dep.package.clone())?
            };
            next.errors.clone_from(&dep.errors);
            if self.legacy_peer_deps {
                next.ignore_peers();
            }
            requests.add(self, next);
            self.apply_overrides()?;
        }
        Ok(location)
    }
}

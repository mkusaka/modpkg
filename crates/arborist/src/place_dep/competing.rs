//! PlaceDep.replaceOldDep for a competing peer set with one ordinary entry.
use super::{child_location, Edge, Node, Requests, Tree};
use crate::EdgeType::{Peer, PeerOptional, Prod};

pub(super) struct Retired {
    owner: String,
    nodes: [Option<Node>; 2],
}

impl Requests {
    /// Reuse the provider and any peer consumer when re-evaluating
    /// their owner. All nested slots were checked before retirement.
    pub(crate) fn restore_peers(&mut self, tree: &mut Tree) -> Option<String> {
        let Retired { owner, nodes } = *self.need_evaluation.take()?;
        for mut node in nodes.into_iter().flatten() {
            node.location = child_location(&owner, &node.name);
            for edge in node.edges_out.values_mut() {
                edge.from.clone_from(&node.location);
            }
            tree.inventory.add(node);
        }
        tree.resolve_edges();
        Some(owner)
    }
}

fn ordinary(node: &Node) -> bool {
    node.target.is_none()
        && node.name == node.package_name()
        && node.version.is_some()
        && !node.inert()
        && node.errors.is_empty()
        && node.package["inBundle"] != true
        && node.package["bundleDependencies"].is_null()
        && node.package["bundledDependencies"].is_null()
        && (node.package["resolved"].is_null()
            || node.package["resolved"]
                .as_str()
                .is_some_and(|url| url.starts_with("https://") || url.starts_with("http://")))
}

impl Tree {
    // A registry spec alone does not prove ownership. Follow the single
    // production entry of each member back to the project. A cycle or alias
    // needs a different placement decision, even if the versions match.
    fn has_plain_entry<'a>(&'a self, mut node: &'a Node) -> bool {
        use modpkg_npm_package_arg::{resolve, Kind};
        let mut seen = std::collections::HashSet::new();
        while !node.location.is_empty() {
            let [(from, name)] = node.edges_in.as_slice() else {
                return false;
            };
            let Some(parent) = self.inventory.get(from) else {
                return false;
            };
            let Some(entry) = parent.edges_out.get(name) else {
                return false;
            };
            if !seen.insert(node.location.as_str())
                || !ordinary(node)
                || node.in_node_modules() != Some("")
                || entry.kind != Prod
                || entry.override_key.is_some()
                || entry.spec != entry.raw_spec
                || !resolve(Some(name), &entry.spec, std::path::Path::new("."))
                    .is_ok_and(|spec| spec.registry == Some(true) && spec.kind != Kind::Alias)
                || !self.edge_valid(entry)
            {
                return false;
            }
            node = parent;
        }
        true
    }

    // A project peer cannot nest its provider. If all the incompatible
    // requests form one independently nestable set, retire that set and
    // schedule its entry for re-evaluation. Never move root declarations.
    pub(super) fn replace_competing_peer(
        &mut self,
        edge: &Edge,
        dep: &Node,
        requests: &mut Requests,
    ) -> Option<String> {
        let root = self.root()?;
        let old = self.inventory.get(edge.to.as_deref()?)?;
        let incoming = self.inventory.get(&edge.from)?;
        // #8726 revisits a direct advisory peer when a later branch
        // introduces an incompatible provider. The incoming request
        // can displace a private group during a fresh resolution.
        let advisory = edge.kind == PeerOptional
            && self.original.is_none()
            && !self.trust_optional_peers
            && incoming.edges_in.first()?.0.is_empty();
        if !root.package["overrides"].is_null()
            || !root.package["workspaces"].is_null()
            || root.edges_out.contains_key(&old.name)
            || old.in_node_modules() != Some("")
            || incoming.edges_out.get(&edge.name)? != edge
            || old.name != dep.name
            || edge.override_key.is_some()
            || !(edge.kind == Peer || advisory)
            || self.edge_valid(edge)
            || !self.satisfied_by(edge, dep)
            || !advisory && (!old.edges_out.is_empty() || !dep.edges_out.is_empty())
            || !old.has_only_pending_dependencies()
            || !dep.has_only_pending_dependencies()
            || !ordinary(old)
            || !ordinary(dep)
            || !self.has_plain_entry(incoming)
        {
            return None;
        }

        let mut losing = None;
        for (from, key) in &old.edges_in {
            let source = self.inventory.get(from)?;
            let request = source.edges_out.get(key)?;
            if !(matches!(request.kind, Peer | Prod) || advisory && request == edge)
                || request.override_key.is_some()
                || modpkg_node_semver::Range::parse(&request.spec).is_err()
            {
                return None;
            }
            if self.satisfied_by(request, dep) {
                continue;
            }
            if !self.edge_valid(request)
                || modpkg_node_semver::intersects(&request.spec, &edge.spec) != Ok(false)
            {
                return None;
            }
            if request.kind == Peer && losing.replace(source).is_some() {
                return None;
            }
        }
        let owner = if let Some(consumer) = losing {
            let [(from, _)] = consumer.edges_in.as_slice() else {
                return None;
            };
            if !self.has_plain_entry(consumer)
                || !advisory && consumer.edges_out.len() != 1
                || !consumer.pending_peer_consumer(&old.name)
            {
                return None;
            }
            self.inventory.get(from)?
        } else {
            // #8726: a single ordinary request can introduce a
            // conflicting provider without a peer consumer of its own.
            if !advisory || old.edges_in.len() != 2 {
                return None;
            }
            let (from, _) = old.edges_in.iter().find(|(from, _)| from != &edge.from)?;
            let owner = self.inventory.get(from)?;
            if !self.has_plain_entry(owner) {
                return None;
            }
            owner
        };
        if let Some(provider) = owner.edges_out.get(&old.name) {
            if provider.kind != Prod
                || provider.to.as_deref() != Some(&old.location)
                || !self.edge_valid(provider)
                || self.satisfied_by(provider, dep)
            {
                return None;
            }
        } else if !advisory || old.edges_in.len() != 2 {
            return None;
        }
        if owner.location.is_empty()
            || owner.location == incoming.location
            || old.edges_in.iter().any(|(source, key)| {
                source != &owner.location
                    && losing.is_none_or(|consumer| source != &consumer.location)
                    && !self.satisfied_by(&self.inventory.nodes[source].edges_out[key], dep)
            })
        {
            return None;
        }
        // No other package can depend on these paths or acquire a new
        // shadowing provider below the owner.
        let subtree = format!("{}/", owner.location);
        let retiring = [Some(&old.location), losing.map(|node| &node.location)];
        if self.inventory.iter().any(|(path, node)| {
            path.starts_with(&subtree)
                || node.target.as_deref() == Some(owner.location.as_str())
                || retiring.iter().flatten().any(|loc| {
                    node.target.as_deref() == Some(loc.as_str())
                        || path
                            .strip_prefix(loc.as_str())
                            .is_some_and(|p| p.starts_with('/'))
                })
        }) {
            return None;
        }

        let owner = owner.location.clone();
        let location = old.location.clone();
        let private = losing.map(|node| node.location.clone());
        let mut next = Node::new(&location, dep.package.clone()).ok()?;
        next.requested_optional_peer = advisory;
        let nodes = [
            private.map(|path| self.inventory.delete(&path).unwrap()),
            self.inventory.delete(&location),
        ];
        self.inventory.add(next);
        self.resolve_edges();
        requests.index = None;
        requests.need_evaluation = Some(Box::new(Retired { owner, nodes }));
        Some(location)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Arborist, CanPlaceDep, InstallStrategy, Shrinkwrap};
    use serde_json::{json, Value};

    fn graph(packages: Value) -> Tree {
        let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":packages})).unwrap();
        Arborist::load_from_shrinkwrap(lock, None).unwrap()
    }

    fn place(tree: &mut Tree, from: &str, name: &str) -> Requests {
        let edge = tree.inventory.nodes[from].edges_out[name].clone();
        let location = child_location("", name);
        let dep = Node::new(&location, json!({"version":"2.0.0"})).unwrap();
        let mut requests = Requests::default();
        let result = tree
            .place_dep_request(
                &edge,
                &dep,
                CanPlaceDep::default(),
                &mut requests,
                &[],
                InstallStrategy::Hoisted,
            )
            .unwrap();
        assert_eq!(result, location);
        requests
    }

    // npm/cli workspaces/arborist/test/place-dep.js:1947-1949.
    #[test]
    fn replace_peer_set_of_non_root_dep_already_in_root() {
        let mut tree = graph(json!({
            "":{"dependencies":{"a":"1","k":"2"}},
            "node_modules/a":{"version":"1.0.0","dependencies":{"b":"1","y":"1"}},
            "node_modules/b":{"version":"1.0.0","peerDependencies":{"y":"1"}},
            "node_modules/y":{"version":"1.0.0"},
            "node_modules/k":{"version":"2.0.0","dependencies":{"l":"2"}},
            "node_modules/l":{"version":"2.0.0","dependencies":{"x":"2","y":"2"}},
            "node_modules/x":{"version":"2.0.0","peerDependencies":{"y":"2"}}
        }));
        let mut requests = place(&mut tree, "node_modules/x", "y");
        let x = tree.resolve("node_modules/k", "x").unwrap();
        let y = tree.resolve(&x, "y").unwrap();
        assert_eq!(y, "node_modules/y");
        assert_eq!(x, "node_modules/x");
        assert_eq!(tree.inventory.nodes[&y].version.as_deref(), Some("2.0.0"));
        assert_eq!(
            requests.restore_peers(&mut tree).as_deref(),
            Some("node_modules/a")
        );
        assert!(tree
            .inventory
            .iter()
            .all(|(_, n)| n.edges_out.values().all(|edge| tree.edge_valid(edge))));
    }

    fn competing() -> Value {
        json!({
            "":{"dependencies":{"a":""}},
            "node_modules/a":{"version":"1.0.0","dependencies":{"j":"1","x":"","y":""}},
            "node_modules/j":{"version":"1.0.0"},
            "node_modules/x":{"version":"1.0.0","peerDependencies":{"j":"1"}},
            "node_modules/y":{"version":"1.0.0","peerDependencies":{"j":"2"}}
        })
    }

    // npm/cli workspaces/arborist/test/place-dep.js:2041-2043 (#325).
    #[test]
    fn prune_competing_peer_set_that_can_be_nested() {
        let mut tree = graph(competing());
        let requests = place(&mut tree, "node_modules/y", "j");
        assert!(tree.inventory.get("node_modules/x").is_none());
        assert_eq!(
            tree.inventory.nodes["node_modules/j"].version.as_deref(),
            Some("2.0.0")
        );
        let pending = requests.need_evaluation.unwrap();
        assert_eq!(pending.owner, "node_modules/a");
    }

    #[test]
    fn re_evaluate_owner_without_refetching_locked_pair() {
        let mut packages = competing();
        packages["node_modules/j"]["resolved"] = json!("https://example.org/j-1.tgz");
        let lock = graph(packages);
        let mut fetched = Vec::new();
        let tree = Arborist::build_ideal_tree_with_lock(
            lock.root().unwrap().package.clone(),
            Some(&lock),
            |edge| {
                fetched.push((edge.name.clone(), edge.spec.clone()));
                Ok(json!({"version":"2.0.0"}))
            },
        )
        .unwrap();
        assert_eq!(fetched, [("j".to_owned(), "2".to_owned())]);
        assert!(tree.inventory.get("node_modules/x").is_none());
        assert_eq!(
            tree.inventory.nodes["node_modules/a/node_modules/j"].package["resolved"],
            "https://example.org/j-1.tgz"
        );
        assert_eq!(
            tree.resolve("node_modules/a/node_modules/x", "j")
                .as_deref(),
            Some("node_modules/a/node_modules/j")
        );
        assert_eq!(
            tree.resolve("node_modules/y", "j").as_deref(),
            Some("node_modules/j")
        );
    }

    #[test]
    fn ambiguous_or_unrooted_branches_do_not_change_the_tree() {
        let mut alias = competing();
        alias[""]["dependencies"]["a"] = json!("npm:a@1");
        let mut peer_alias = competing();
        peer_alias["node_modules/a"]["dependencies"]["y"] = json!("npm:y@1");
        let mut stale = competing();
        stale["node_modules/a"]["dependencies"]["y"] = json!("2");
        let mut cycle = competing();
        cycle[""] = json!({});
        cycle["node_modules/y"]["dependencies"] = json!({"a":"1"});
        let mut occupied = competing();
        occupied["node_modules/a/node_modules/z"] = json!({"version":"1.0.0"});

        for packages in [alias, peer_alias, stale, cycle, occupied] {
            let mut tree = graph(packages);
            let before = tree.inventory.nodes.clone();
            let edge = tree.inventory.nodes["node_modules/y"].edges_out["j"].clone();
            let dep = Node::new("node_modules/j", json!({"version":"2.0.0"})).unwrap();
            assert_eq!(tree.place_dep(&edge, &dep).unwrap_err().code, "ERESOLVE");
            assert_eq!(tree.inventory.nodes, before);
        }
    }

    #[test]
    fn preserve_root_and_shared_consumers_on_conflict() {
        for name in ["j", "x"] {
            let mut packages = competing();
            packages[""]["dependencies"][name] = json!("1");
            let mut tree = graph(packages);
            let edge = tree.inventory.nodes["node_modules/y"].edges_out["j"].clone();
            let dep = Node::new("node_modules/j", json!({"version":"2.0.0"})).unwrap();
            assert_eq!(tree.place_dep(&edge, &dep).unwrap_err().code, "ERESOLVE");
            assert_eq!(
                tree.inventory.nodes["node_modules/j"].version.as_deref(),
                Some("1.0.0")
            );
            assert!(tree.inventory.get("node_modules/x").is_some());
        }
    }
}

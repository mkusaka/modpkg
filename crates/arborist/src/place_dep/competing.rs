//! PlaceDep.replaceOldDep for peer sets with independent ordinary entries.
use super::{child_location, Edge, Node, Requests, Tree};
use crate::EdgeType::{Dev, Optional, Peer, PeerOptional, Prod};

pub(super) struct Retired {
    owners: indexmap::IndexSet<String>,
    nodes: Vec<(String, Node)>,
}

impl Requests {
    /// Reuse the provider and any peer consumer when re-evaluating
    /// their owner. All nested slots were checked before retirement.
    pub(crate) fn restore_peers(&mut self, tree: &mut Tree) -> Option<indexmap::IndexSet<String>> {
        let Retired { owners, nodes } = *self.need_evaluation.take()?;
        for (owner, mut node) in nodes {
            node.location = child_location(&owner, &node.name);
            for edge in node.edges_out.values_mut() {
                edge.from.clone_from(&node.location);
            }
            tree.inventory.add(node);
        }
        tree.resolve_edges();
        Some(owners)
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
    // ordinary entry of each member back to the project. A cycle or alias
    // needs a different placement decision, even if the versions match.
    fn has_plain_entry<'a>(&'a self, mut node: &'a Node, advisory: bool) -> bool {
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
            let eligible = entry.kind == Prod
                || advisory && (entry.kind == Optional || from.is_empty() && entry.kind == Dev);
            if !seen.insert(node.location.as_str())
                || !ordinary(node)
                || node.in_node_modules() != Some("")
                || !eligible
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

    // PlaceDep can move a previously visited group below its owner
    // when ordinary requests still resolve to the same hoisted leaves.
    // The caller separately checks that both destination slots are free.
    fn movable_peer_children(&self, node: &Node, provider: &Node) -> bool {
        node.package["hasShrinkwrap"] != true
            && node.edges_out.values().all(|edge| {
                if edge.peer() {
                    return edge.to.as_deref() == Some(provider.location.as_str())
                        && node.location != provider.location;
                }
                matches!(edge.kind, Prod | Optional)
                    && edge.override_key.is_none()
                    && modpkg_node_semver::Range::parse(&edge.spec).is_ok()
                    && edge.to.as_deref().is_none_or(|slot| {
                        self.inventory.get(slot).is_some_and(|child| {
                            child.in_node_modules() == Some("")
                                && child.location != provider.location
                                && child.edges_out.is_empty()
                                && ordinary(child)
                                && self.edge_valid(edge)
                        })
                    })
            })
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
        let advisory = self.repair_direct_advisory(edge, incoming);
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
            || !self.movable_peer_children(old, old)
            || !dep.has_only_pending_dependencies()
            || !ordinary(old)
            || !ordinary(dep)
            || !self.has_plain_entry(incoming, advisory)
        {
            return None;
        }

        let mut retiring = indexmap::IndexMap::new();
        let mut owners = indexmap::IndexSet::new();
        for (from, key) in &old.edges_in {
            let source = self.inventory.get(from)?;
            let request = source.edges_out.get(key)?;
            let eligible = matches!(request.kind, Peer | Prod)
                || advisory && matches!(request.kind, PeerOptional | Optional);
            if !eligible
                || request.override_key.is_some()
                || modpkg_node_semver::Range::parse(&request.spec).is_err()
            {
                return None;
            }
            if self.satisfied_by(request, dep) {
                continue;
            }
            // For a fresh advisory repair the selected versions, not
            // a hypothetical common version, determine which nodes move.
            if !self.edge_valid(request)
                || !advisory
                    && modpkg_node_semver::intersects(&request.spec, &edge.spec) != Ok(false)
            {
                return None;
            }
            if request.peer() {
                let [(parent, _)] = source.edges_in.as_slice() else {
                    return None;
                };
                if !advisory && !retiring.is_empty()
                    || !self.has_plain_entry(source, advisory)
                    || !advisory && source.edges_out.len() != 1
                    || !self.movable_peer_children(source, old)
                {
                    return None;
                }
                owners.insert(parent.clone());
                retiring.insert(from.clone(), parent.clone());
            } else if advisory {
                owners.insert(from.clone());
            }
        }
        // Disjoint branches can share a leaf before the direct peer
        // arrives. Each owner needs its own copy after retirement.
        if owners.is_empty() || owners.len() > 1 && !old.edges_out.is_empty() {
            return None;
        }
        for location in &owners {
            let owner = self.inventory.get(location)?;
            if location.is_empty()
                || location == &incoming.location
                || retiring.contains_key(location)
                || !self.has_plain_entry(owner, advisory)
            {
                return None;
            }
            if let Some(pin) = owner.edges_out.get(&old.name) {
                if !(pin.kind == Prod || advisory && pin.kind == Optional)
                    || pin.to.as_deref() != Some(&old.location)
                    || !self.edge_valid(pin)
                    || !advisory && self.satisfied_by(pin, dep)
                {
                    return None;
                }
            } else if !advisory {
                return None;
            }
        }
        if old.edges_in.iter().any(|(source, key)| {
            !owners.contains(source)
                && !retiring.contains_key(source)
                && !self.satisfied_by(&self.inventory.nodes[source].edges_out[key], dep)
        }) {
            return None;
        }
        // Validate every destination and link before detaching any group.
        let involved = |path: &str| {
            path == old.location || owners.contains(path) || retiring.contains_key(path)
        };
        if self.inventory.iter().any(|(path, node)| {
            node.target.as_deref().is_some_and(involved)
                || path.match_indices('/').any(|(i, _)| involved(&path[..i]))
        }) {
            return None;
        }

        let location = old.location.clone();
        let mut next = Node::new(&location, dep.package.clone()).ok()?;
        next.requested_optional_peer = advisory;
        let mut nodes = Vec::with_capacity(retiring.len() + owners.len());
        for (path, owner) in retiring {
            nodes.push((owner, self.inventory.delete(&path).unwrap()));
        }
        let mut provider = self.inventory.delete(&location).unwrap();
        provider.edges_in.clear();
        for owner in owners.iter().skip(1) {
            nodes.push((owner.clone(), provider.clone()));
        }
        nodes.push((owners[0].clone(), provider));
        self.inventory.add(next);
        self.resolve_edges();
        requests.index = None;
        requests.need_evaluation = Some(Box::new(Retired { owners, nodes }));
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
        let owners = requests.restore_peers(&mut tree).unwrap();
        assert_eq!(owners.len(), 1);
        assert!(owners.contains("node_modules/a"));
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
        assert_eq!(pending.owners.len(), 1);
        assert!(pending.owners.contains("node_modules/a"));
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

    // npm/cli 7acc3775 PlaceDep.replaceOldDep. A second owner may
    // block re-evaluation after the first group was found movable.
    // Check every destination before mutating the original inventory.
    #[test]
    fn a_blocked_second_group_leaves_the_first_group_intact() {
        let mut tree = graph(json!({
            "":{"dependencies":{"b":"1","c":"1","z":"1"}},
            "node_modules/b":{"version":"1.0.0","dependencies":{"j":"1"}},
            "node_modules/c":{"version":"1.0.0","dependencies":{"x":"1"}},
            "node_modules/j":{"version":"1.0.0","peerDependencies":{"k":"1"}},
            "node_modules/x":{"version":"1.0.0","peerDependencies":{"k":"1"}},
            "node_modules/k":{"version":"1.0.0"},
            "node_modules/z":{
                "version":"1.0.0","peerDependencies":{"k":"2"},
                "peerDependenciesMeta":{"k":{"optional":true}}
            },
            "node_modules/c/node_modules/keep":{"version":"1.0.0"}
        }));
        tree.original = None;
        let before = tree.inventory.nodes.clone();
        let edge = tree.inventory.nodes["node_modules/z"].edges_out["k"].clone();
        let dep = Node::new("node_modules/k", json!({"version":"2.0.0"})).unwrap();
        let mut requests = Requests::default();
        let placed = tree.replace_competing_peer(&edge, &dep, &mut requests);
        assert!(placed.is_none());
        assert!(requests.need_evaluation.is_none());
        assert_eq!(tree.inventory.nodes, before);

        tree.inventory.delete("node_modules/c/node_modules/keep");
        let placed = tree.replace_competing_peer(&edge, &dep, &mut requests);
        assert_eq!(placed.as_deref(), Some("node_modules/k"));
        let owners = requests.restore_peers(&mut tree).unwrap();
        assert_eq!(owners.len(), 2);
        assert!(owners.contains("node_modules/b"));
        assert!(owners.contains("node_modules/c"));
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

//! lib/calc-dep-flags.js. Flags are indexed by graph location so a calculation
//! does not mutate the original lock metadata.
use crate::{EdgeType, Tree};
use indexmap::IndexMap;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Flags {
    pub dev: bool,
    pub optional: bool,
    pub dev_optional: bool,
    pub extraneous: bool,
    pub peer: bool,
}

impl Flags {
    /// Node.shouldOmit in lib/node.js. A shared dev/optional node is needed
    /// unless both paths have been disabled.
    pub fn should_omit(self, omit: Self) -> bool {
        self.dev && omit.dev
            || self.peer && omit.peer
            || self.optional && omit.optional
            || self.dev_optional && omit.dev && omit.optional
    }

    pub(crate) const RESET: Self = Self {
        dev: true,
        optional: true,
        dev_optional: true,
        extraneous: true,
        peer: true,
    };

    fn unset(&mut self, keep: Self) -> bool {
        let old = *self;
        self.dev &= keep.dev;
        self.optional &= keep.optional;
        self.dev_optional &= keep.dev_optional;
        self.extraneous &= keep.extraneous;
        self.peer &= keep.peer;
        old != *self
    }
}

impl Tree {
    // diffNode and printable.js read flags already assigned to each Node.
    // loadVirtual keeps lock flags unless #checkRootEdges rejected them.
    // Fresh install graphs derive flags from reachability.
    pub(crate) fn inspection_flags(&self) -> Result<IndexMap<&str, Flags>, crate::Error> {
        if self.inventory.uses_virtual_metadata()
            || self.inventory.scanned_packages && self.supplied_virtual_root
        {
            self.virtual_flags()
        } else {
            Ok(self.calc_dep_flags(Flags::default()))
        }
    }

    /// Node.shouldOmit only applies below the project or a declared
    /// workspace. A named directory reached through an ordinary file link
    /// has its own physical top and manages its own dependencies.
    pub fn should_omit_at(&self, location: &str, flags: Flags, omit: Flags) -> bool {
        if !flags.should_omit(omit) {
            return false;
        }
        // The project can itself be a link. Node.top stops at a direct
        // child of the global prefix but follows ordinary parents all the
        // way to the root target or owning workspace.
        self.top_node(location, self.inventory.global_root.is_some())
            .is_some_and(|top| {
                self.is_project_root(top) || (!top.unnamed_local && self.is_workspace(top))
            })
    }

    pub fn calc_dep_flags(&self, root: Flags) -> IndexMap<&str, Flags> {
        self.flags_for_install(root, false)
    }

    /// Fresh installs may need a nested peerOptional provider to isolate two
    /// branches. npm still marks that provider extraneous in lock metadata.
    pub(crate) fn flags_for_install(
        &self,
        root: Flags,
        keep_optional_peers: bool,
    ) -> IndexMap<&str, Flags> {
        self.walk_dep_flags(root, keep_optional_peers, None)
    }

    // loadVirtual only resets entries in its own nodes map. Retained
    // children enter calcDepFlags with the flags from the supplied tree.
    pub(crate) fn hydrated_dep_flags(&self) -> IndexMap<&str, Flags> {
        self.walk_dep_flags(Flags::default(), false, Some(&self.inventory.supplied_flags))
    }

    fn walk_dep_flags(
        &self,
        root: Flags,
        keep_optional_peers: bool,
        initial: Option<&std::collections::HashMap<String, Flags>>,
    ) -> IndexMap<&str, Flags> {
        let mut flags: IndexMap<_, _> = self
            .inventory
            .iter()
            .map(|(loc, _)| (loc, Flags::RESET))
            .collect();
        if let Some(initial) = initial {
            for (location, value) in initial {
                if let Some(slot) = flags.get_mut(location.as_str()) {
                    *slot = *value;
                }
            }
        }
        self.propagate_dep_flags(root, keep_optional_peers, flags)
    }

    /// The seed map must follow inventory order, as in walk_dep_flags.
    pub(crate) fn propagate_dep_flags<'a>(
        &'a self,
        root: Flags,
        keep_optional_peers: bool,
        mut flags: IndexMap<&'a str, Flags>,
    ) -> IndexMap<&'a str, Flags> {
        let Some(root_index) = flags.get_index_of("") else {
            return flags;
        };
        flags[root_index] = root;
        // Restore just the optional path's contribution. It never
        // supplies reachability or clears peer/optional. Walking the
        // live dev path then propagates the overlap to descendants.
        if root == Flags::default() {
            for location in &self.inventory.pruned_optional_paths {
                if let Some(slot) = flags.get_mut(location.as_str()) {
                    slot.dev = false;
                }
            }
        }
        // The inventory and flags keep identical insertion order throughout
        // the walk. Carry indices so a revisit needs no location hashing.
        let mut seen = vec![false; flags.len()];
        let mut queue = vec![root_index];
        while let Some(index) = queue.pop() {
            seen[index] = true;
            let node = &self.inventory.nodes[index];
            let location = node.location.as_str();
            let current = flags[index];
            if !current.extraneous && !location.is_empty() && node.in_node_modules() != Some("") {
                // npm walks resolveParent, not the textual prefixes of a
                // relative path. The parent of ".." is "../..", and a link
                // to "../.." must not retain its child "..".
                for ancestor in self.ancestry(location).skip(1) {
                    let parent = &mut flags[ancestor.location.as_str()];
                    if !parent.extraneous {
                        break;
                    }
                    parent.extraneous = false;
                }
            }
            if let Some(target) = node.target.as_deref() {
                // A detached link can outlive its target during pruning.
                // Like a null Link.target in Arborist it has no child to visit.
                let Some((slot, _, target_flags)) = flags.get_full_mut(target) else {
                    continue;
                };
                if target_flags.unset(current) || !seen[slot] {
                    queue.push(slot)
                }
                continue;
            }
            for edge in node.edges_out.values() {
                let Some(to) = edge.to.as_deref() else {
                    continue;
                };
                // #fixDepFlags precedes #idealTreePrune. Reconnecting
                // an optional peer to an ancestor after pruning must
                // not reclassify that ancestor or its dependencies.
                if edge.kind == EdgeType::PeerOptional
                    && self
                        .inventory
                        .pruned_peer_fallbacks
                        .get(location)
                        .is_some_and(|targets| targets.iter().any(|target| target == to))
                {
                    continue;
                }
                let dev = current.dev || edge.kind == EdgeType::Dev;
                let optional = current.optional || edge.optional();
                // A nested optional peer may be the only thing preventing its
                // consumer from resolving an incompatible ancestor provider.
                // An optional peer without that conflict remains extraneous.
                // Explicitly selected peer versions also survive placement
                // when other consumers had to nest their own versions.
                let keep_provider = keep_optional_peers
                    && edge.kind == EdgeType::PeerOptional
                    && (self
                        .inventory
                        .get(to)
                        .is_some_and(|n| n.requested_optional_peer)
                        || self
                            .parent_of(to)
                            .and_then(|parent| self.resolve_parent_location(parent))
                            .and_then(|ancestor| self.resolve(ancestor, &edge.name))
                            .and_then(|key| self.inventory.get(&key))
                            .is_some_and(|other| !self.satisfied_by(edge, other)));
                let Some((slot, _, child_flags)) = flags.get_full_mut(to) else {
                    continue;
                };
                if child_flags.unset(Flags {
                    dev,
                    optional,
                    dev_optional: current.dev_optional || dev || optional,
                    extraneous: current.extraneous
                        || edge.kind == EdgeType::PeerOptional && !keep_provider,
                    peer: current.peer || edge.peer(),
                }) {
                    queue.push(slot);
                }
            }
        }
        seen[root_index] = false;
        for (visited, f) in seen.into_iter().zip(flags.values_mut()) {
            if visited {
                f.dev_optional &= !(f.dev || f.optional);
            }
        }
        flags
    }
}

#[cfg(test)]
mod tests {
    use super::Flags;
    use crate::{Arborist, Shrinkwrap};
    use serde_json::json;

    // npm/cli 7acc3775 lib/node.js canDedupe and lib/calc-dep-flags.js.
    // The next provider is in the enclosing workspace, not at the root.
    #[test]
    fn optional_peer_fallback_uses_the_nearest_workspace_and_accept_range() {
        let local = "packages/a/inner/node_modules/peer";
        for (outer, root) in [("1.0.0", "2.0.0"), ("2.0.0", "1.0.0")] {
            for accept in [false, true] {
                let mut consumer = json!({
                    "version":"1.0.0","peerDependencies":{"peer":"1"},
                    "peerDependenciesMeta":{"peer":{"optional":true}}
                });
                if accept {
                    consumer["acceptDependencies"] = json!({"peer":"2"});
                }
                let packages = json!({
                    "":{"name":"root","workspaces":["packages/a","packages/a/inner"],
                        "dependencies":{"peer":root}},
                    "node_modules/peer":{"version":root},
                    "node_modules/a":{"link":true,"resolved":"packages/a"},
                    "node_modules/inner":{"link":true,"resolved":"packages/a/inner"},
                    "packages/a":{"name":"a","version":"1.0.0","dependencies":{"peer":outer}},
                    "packages/a/node_modules/peer":{"version":outer},
                    "packages/a/inner":{"name":"inner","version":"1.0.0",
                        "dependencies":{"consumer":"1"}},
                    "packages/a/inner/node_modules/consumer":consumer,
                    (local):{"version":"1.0.0"}
                });
                let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":packages}));
                let tree = Arborist::load_from_shrinkwrap(lock.unwrap(), None).unwrap();
                let removable = outer == "1.0.0" || accept;
                assert_eq!(tree.can_dedupe(local, true, false), removable);
                assert!(tree.calc_dep_flags(Flags::default())[local].extraneous);
                let flags = tree.flags_for_install(Flags::default(), true);
                assert_eq!(flags[local].extraneous, removable);
                assert!(flags[local].peer && flags[local].optional);
            }
        }
    }

    // npm/cli 7acc3775 test/calc-dep-flags.js "no reset" and "multiple
    // links to one target keep the most permissive flags". Add a cycle
    // and an unvisited node, varying the position of the root.
    #[test]
    fn shared_target_cycle_preserves_seed_and_unvisited_flags() {
        let lock = Shrinkwrap::from_json(json!({
            "lockfileVersion":3,
            "packages":{
                "":{
                    "name":"root","dependencies":{"prod":"file:lib"},
                    "devDependencies":{"dev":"file:lib"},
                    "optionalDependencies":{"opt":"file:lib"}
                },
                "node_modules/prod":{"link":true,"resolved":"lib"},
                "node_modules/dev":{"link":true,"resolved":"lib"},
                "node_modules/opt":{"link":true,"resolved":"lib"},
                "lib":{
                    "name":"lib","version":"1.0.0",
                    "dependencies":{"prod":"file:../lib","leaf":"1"}
                },
                "node_modules/leaf":{"version":"1.0.0"},
                "node_modules/unused":{"version":"1.0.0"}
            }
        }))
        .unwrap();
        let mut tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
        for _ in 0..2 {
            tree.inventory.nodes.reverse();
            tree.inventory.nodes[""].edges_out.reverse();
            for dev in [false, true] {
                let seed = Flags {
                    dev,
                    dev_optional: dev,
                    ..Flags::default()
                };
                let flags = tree.calc_dep_flags(seed);
                assert_eq!(flags[""], seed);
                assert_eq!(flags["node_modules/unused"], Flags::RESET);
                let shared = Flags {
                    dev,
                    ..Flags::default()
                };
                for path in ["lib", "node_modules/prod", "node_modules/leaf"] {
                    assert_eq!(flags[path], shared, "{path}");
                }
                let local = Flags {
                    dev: true,
                    ..shared
                };
                let opt = Flags {
                    optional: true,
                    ..shared
                };
                assert_eq!(flags["node_modules/dev"], local);
                assert_eq!(flags["node_modules/opt"], opt);
            }
        }
    }

    // npm/cli 7acc3775 workspaces/arborist/lib/calc-dep-flags.js and
    // Node.shouldOmit. Bits 0, 1 and 2 omit dev, optional and peer.
    #[test]
    fn workspace_peer_cycle_with_missing_providers() {
        let lock = Shrinkwrap::from_json(json!({
            "lockfileVersion": 3,
            "packages": {
                "": {"name":"root","workspaces":["app","kit"]},
                "node_modules/app": {"link":true,"resolved":"app"},
                "node_modules/kit": {"link":true,"resolved":"kit"},
                "app": {"name":"app","devDependencies":{"shared":"*","local":"*"}},
                "kit": {"name":"kit","optionalDependencies":{"shared":"*"}},
                "app/node_modules/local": {"version":"1.0.0"},
                "node_modules/shared": {
                    "version":"1.0.0",
                    "peerDependencies":{"plugin":"*","missing":"*","orphan":"*"},
                    "peerDependenciesMeta":{"missing":{"optional":true},"orphan":{"optional":true}}
                },
                "node_modules/plugin": {
                    "version":"1.0.0",
                    "peerDependencies":{"shared":"*","absent":"*"},
                    "dependencies":{"leaf":"*"}
                },
                "node_modules/leaf": {"version":"1.0.0"},
                "node_modules/orphan": {"version":"1.0.0"}
            }
        }))
        .unwrap();
        let mut tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
        let shared = tree.inventory.get("node_modules/shared").unwrap();
        let plugin = tree.inventory.get("node_modules/plugin").unwrap();
        assert!(shared.edges_out["missing"].to.is_none());
        assert!(plugin.edges_out["absent"].to.is_none());
        let back = &plugin.edges_out["shared"];
        assert_eq!(back.to.as_ref(), Some(&shared.location));

        let prod = Flags::default();
        let local = Flags { dev: true, ..prod };
        let overlap = Flags {
            dev_optional: true,
            ..prod
        };
        let peer = Flags {
            peer: true,
            ..overlap
        };
        let orphan = Flags {
            peer: true,
            optional: true,
            extraneous: true,
            ..prod
        };
        let expected: [(&str, Flags, &[u8]); 10] = [
            ("", prod, &[]),
            ("app", prod, &[]),
            ("kit", prod, &[]),
            ("node_modules/app", prod, &[]),
            ("node_modules/kit", prod, &[]),
            ("app/node_modules/local", local, &[1, 3, 5, 7]),
            ("node_modules/shared", overlap, &[3, 7]),
            ("node_modules/plugin", peer, &[3, 4, 5, 6, 7]),
            ("node_modules/leaf", peer, &[3, 4, 5, 6, 7]),
            ("node_modules/orphan", orphan, &[2, 3, 4, 5, 6, 7]),
        ];
        // Visit the cycle first from each branch. A later path must
        // propagate cleared flags to peers already visited and their deps.
        for reverse in [false, true] {
            if reverse {
                tree.inventory.nodes[""].edges_out.reverse();
            }
            let flags = tree.calc_dep_flags(prod);
            assert_eq!(flags.len(), expected.len());
            for (path, want, omitted) in expected {
                assert_eq!(flags[path], want, "{path}");
                for mask in 0..8 {
                    let omit = Flags {
                        dev: mask & 1 != 0,
                        optional: mask & 2 != 0,
                        peer: mask & 4 != 0,
                        ..prod
                    };
                    assert_eq!(
                        tree.should_omit_at(path, flags[path], omit),
                        omitted.contains(&mask),
                        "{path} mask={mask} reverse={reverse}"
                    );
                }
            }
        }
    }
}

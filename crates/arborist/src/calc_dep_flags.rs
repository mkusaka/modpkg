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
        let mut flags: IndexMap<_, _> = self
            .inventory
            .iter()
            .map(|(loc, _)| (loc, Flags::RESET))
            .collect();
        let Some((root_index, _, root_flags)) = flags.get_full_mut("") else {
            return flags;
        };
        *root_flags = root;
        // The flag map keeps a stable order throughout the walk. Use its
        // dense indices instead of hashing and retaining every path again.
        let bit = |index: usize| 1u64 << (index % 64);
        // Do not size this to the whole inventory: a project with isolated
        // or extraneous packages may only reach its first few entries.
        let mut seen = Vec::<u64>::new();
        // Queue the index obtained during edge lookup. This avoids retaining
        // a second path slice and hashing it again when we visit the node.
        let mut queue = vec![root_index];
        while let Some(index) = queue.pop() {
            let (&location, &current) = flags.get_index(index).unwrap();
            let word = index / 64;
            if word >= seen.len() {
                seen.resize(word + 1, 0);
            }
            seen[word] |= bit(index);
            let node = &self.inventory.nodes[location];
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
                let Some((index, _, target_flags)) = flags.get_full_mut(target) else {
                    continue;
                };
                if target_flags.unset(current)
                    || seen
                        .get(index / 64)
                        .is_none_or(|word| word & bit(index) == 0)
                {
                    queue.push(index)
                }
                continue;
            }
            if let Some(providers) = self.pre_bundle_providers.get(location) {
                for to in providers {
                    if let Some((i, _, child)) = flags.get_full_mut(to.as_str()) {
                        // These were production edges, so all classification
                        // bits propagate exactly as they would from the owner.
                        if child.unset(current) {
                            queue.push(i);
                        }
                    }
                }
            }
            for edge in node.edges_out.values() {
                let Some(to) = edge.to.as_deref() else {
                    continue;
                };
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
                        || to.rsplit_once("/node_modules/").is_some_and(|(parent, _)| {
                            let ancestor = parent
                                .rsplit_once("/node_modules/")
                                .map_or("", |(prefix, _)| prefix);
                            self.resolve(ancestor, &edge.name)
                                .and_then(|key| self.inventory.get(&key))
                                .is_some_and(|other| !other.dep_valid(&edge.spec))
                        }));
                let Some((index, _, child_flags)) = flags.get_full_mut(to) else {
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
                    queue.push(index);
                }
            }
        }
        seen[root_index / 64] &= !bit(root_index);
        for (chunk, mut bits) in seen.into_iter().enumerate() {
            while bits != 0 {
                let index = chunk * 64 + bits.trailing_zeros() as usize;
                let (_, f) = flags.get_index_mut(index).unwrap();
                f.dev_optional &= !(f.dev || f.optional);
                bits &= bits - 1;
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

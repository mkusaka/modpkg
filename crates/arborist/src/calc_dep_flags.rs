//! lib/calc-dep-flags.js. Flags are indexed by graph location so a calculation
//! does not mutate the original lock metadata.
use crate::{EdgeType, Tree};
use indexmap::IndexMap;
use std::collections::HashSet;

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
    pub(crate) fn should_omit_at(&self, location: &str, flags: Flags, omit: Flags) -> bool {
        if !flags.should_omit(omit) {
            return false;
        }
        if location.is_empty() {
            return true;
        }
        if location.starts_with("node_modules/") {
            // Node.top stops at a direct child of the global prefix
            // (globalTop), even though the prefix itself isProjectRoot.
            return self.inventory.global_root.is_none();
        }
        location
            .split_once("/node_modules/")
            .is_some_and(|(top, _)| {
                self.inventory
                    .get(top)
                    .is_some_and(|node| !node.unnamed_local && self.is_workspace(node))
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
        if !flags.contains_key("") {
            return flags;
        }
        flags.insert("", root);
        let mut seen = HashSet::new();
        let mut queue = vec![""];
        while let Some(location) = queue.pop() {
            seen.insert(location);
            let node = &self.inventory.nodes[location];
            let current = flags[location];
            if !current.extraneous {
                let mut child = location;
                while let Some((parent, _)) = child.rsplit_once('/') {
                    if let Some(f) = flags.get_mut(parent) {
                        if !f.extraneous {
                            break;
                        }
                        f.extraneous = false;
                    }
                    child = parent;
                }
            }
            if let Some(target) = node.target.as_deref() {
                // A detached link can outlive its target during pruning.
                // Like a null Link.target in Arborist it has no child to visit.
                let Some(target_flags) = flags.get_mut(target) else {
                    continue;
                };
                if target_flags.unset(current) || !seen.contains(target) {
                    queue.push(target)
                }
                continue;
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
                let Some(child_flags) = flags.get_mut(to) else {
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
                    queue.push(to);
                }
            }
        }
        seen.remove("");
        for location in seen {
            let f = &mut flags[location];
            f.dev_optional &= !(f.dev || f.optional);
        }
        flags
    }
}

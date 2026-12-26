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

    const RESET: Self = Self {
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
    pub fn calc_dep_flags(&self, root: Flags) -> IndexMap<&str, Flags> {
        let mut flags: IndexMap<_, _> = self
            .inventory
            .iter()
            .map(|(loc, _)| (loc, Flags::RESET))
            .collect();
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
                if flags[target].unset(current) || !seen.contains(target) {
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
                if flags[to].unset(Flags {
                    dev,
                    optional,
                    dev_optional: current.dev_optional || dev || optional,
                    extraneous: current.extraneous || edge.kind == EdgeType::PeerOptional,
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

//! Arborist's DepsQueue orders nodes by physical depth and then by path.
//! Multiple consumers can enqueue the same node before it is visited.
use std::{
    cmp::Ordering,
    collections::{BTreeMap, BTreeSet},
    sync::LazyLock,
};

#[derive(PartialEq, Eq)]
struct Entry {
    depth: usize,
    location: String,
}

impl Entry {
    fn new(location: String) -> Self {
        let depth = queue_depth(&location);
        Self { depth, location }
    }
}

// Node.depth follows package parents and resets at a physical top.
// A directory inside node_modules can start its own dependency tree.
pub(super) fn queue_depth(mut location: &str) -> usize {
    let mut depth = 0;
    while let Some(parent) = crate::node::package_parent(location) {
        depth += 1;
        location = parent;
    }
    depth
}

/// npm uses the same English path collation for ideal-tree placement
/// and the lifecycle and bin queues in rebuild.js.
pub(super) fn compare_paths(a: &str, b: &str) -> Ordering {
    static ENGLISH: LazyLock<icu_collator::CollatorBorrowed<'static>> = LazyLock::new(|| {
        icu_collator::Collator::try_new(icu_locale_core::locale!("en").into(), Default::default())
            .expect("compiled English collation data")
    });
    ENGLISH.compare(a, b)
}

impl Ord for Entry {
    fn cmp(&self, other: &Self) -> Ordering {
        self.depth
            .cmp(&other.depth)
            .then_with(|| compare_paths(&self.location, &other.location))
            // Distinct Unicode paths may sort equally.
            .then_with(|| self.location.cmp(&other.location))
    }
}
impl PartialOrd for Entry {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

#[derive(Default)]
pub(super) struct DepsQueue(BTreeSet<Entry>);

impl DepsQueue {
    pub(super) fn push(&mut self, location: String) {
        self.0.insert(Entry::new(location));
    }
    pub(super) fn pop(&mut self) -> Option<String> {
        self.0.pop_first().map(|e| e.location)
    }
    /// Prefer the selected members at the same depth. All workspace roots
    /// precede their transitive packages, which then share one sorted queue.
    pub(super) fn pop_with_deferred(&mut self, deferred: &mut Self) -> Option<String> {
        if let Some(member) = deferred.0.first() {
            if self
                .0
                .first()
                .is_none_or(|entry| entry.depth > member.depth)
            {
                return deferred.pop();
            }
        }
        self.pop()
    }

    pub(super) fn relocate(&mut self, moves: &BTreeMap<String, String>) {
        for (from, to) in moves {
            if self.0.remove(&Entry::new(from.clone())) {
                self.push(to.clone());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::DepsQueue;

    // npm/cli 7acc3775 lib/node.js depth and the depth/path sorts in
    // lib/arborist/{build-ideal-tree,rebuild}.js.
    #[test]
    fn physical_top_resets_the_depth_of_its_scoped_children() {
        let mut queue = DepsQueue::default();
        let physical = "node_modules/host/physical";
        let leaf = "node_modules/host/physical/node_modules/@scope/leaf";
        let direct = "node_modules/z";
        let nested = "node_modules/host/node_modules/nested";
        for location in [nested, leaf, direct, physical] {
            queue.push(location.into());
        }
        for (depth, expected) in [(0, physical), (1, leaf), (1, direct), (2, nested)] {
            assert_eq!(super::queue_depth(expected), depth);
            assert_eq!(queue.pop().as_deref(), Some(expected));
        }
    }

    #[test]
    fn workspace_names_do_not_add_dependency_levels() {
        let mut queue = DepsQueue::default();
        let member = "a-node_modules/site/node_modules/@scope/a";
        let direct = "node_modules/z";
        let nested = "node_modules/a/node_modules/b";
        for location in [nested, direct, member] {
            queue.push(location.into());
        }
        for expected in [member, direct, nested] {
            assert_eq!(queue.pop().as_deref(), Some(expected));
        }
    }

    #[test]
    fn workspace_selection_preserves_transitive_depth_order() {
        let mut queue = DepsQueue::default();
        let mut deferred = DepsQueue::default();
        deferred.push("packages/a".into());
        queue.push("packages/b".into());
        let next =
            |queue: &mut DepsQueue, other: &mut DepsQueue| queue.pop_with_deferred(other).unwrap();
        assert_eq!(next(&mut queue, &mut deferred), "packages/b");
        queue.push("packages/b/node_modules/mkdirp".into());
        assert_eq!(next(&mut queue, &mut deferred), "packages/a");
        queue.push("packages/a/node_modules/mkdirp".into());
        assert_eq!(
            next(&mut queue, &mut deferred),
            "packages/a/node_modules/mkdirp"
        );
        assert_eq!(
            next(&mut queue, &mut deferred),
            "packages/b/node_modules/mkdirp"
        );
    }
}

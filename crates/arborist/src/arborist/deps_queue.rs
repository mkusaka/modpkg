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

// A workspace directory ending in "node_modules" is not another
// dependency level. Count only complete path components in both queues.
pub(super) fn queue_depth(location: &str) -> usize {
    location
        .split('/')
        .filter(|part| *part == "node_modules")
        .count()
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

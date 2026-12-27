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
        let depth = location
            .split('/')
            .filter(|part| *part == "node_modules")
            .count();
        Self { depth, location }
    }
}

impl Ord for Entry {
    fn cmp(&self, other: &Self) -> Ordering {
        static ENGLISH: LazyLock<icu_collator::CollatorBorrowed<'static>> = LazyLock::new(|| {
            icu_collator::Collator::try_new(
                icu_locale_core::locale!("en").into(),
                Default::default(),
            )
            .expect("compiled English collation data")
        });
        self.depth
            .cmp(&other.depth)
            .then_with(|| ENGLISH.compare(&self.location, &other.location))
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
    pub(super) fn relocate(&mut self, moves: &BTreeMap<String, String>) {
        for (from, to) in moves {
            if self.0.remove(&Entry::new(from.clone())) {
                self.push(to.clone());
            }
        }
    }
}

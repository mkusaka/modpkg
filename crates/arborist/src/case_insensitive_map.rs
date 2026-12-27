//! Ordered package children from Arborist's lib/case-insensitive-map.js.
use crate::{Node, Tree};
use icu_normalizer::DecomposingNormalizer;
use indexmap::IndexMap;
use std::{borrow::Cow, hash::Hash};

/// Preserve non-string identities without turning them into package names.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub enum Key<S, K = ()> {
    Text(S),
    Other(K),
}

#[cfg(test)]
thread_local! {
    static NORMALIZED: std::cell::RefCell<Vec<(String, String)>> = const {
        std::cell::RefCell::new(Vec::new())
    };
}

pub(crate) fn normalize(name: &str) -> Cow<'_, str> {
    if name
        .bytes()
        .all(|b| b.is_ascii() && !b.is_ascii_uppercase())
    {
        return Cow::Borrowed(name);
    }
    let text = DecomposingNormalizer::new_nfkd().normalize(name);
    #[cfg(test)]
    NORMALIZED.with_borrow_mut(|calls| calls.push((name.to_owned(), text.to_string())));
    Cow::Owned(text.to_lowercase())
}

/// Track a noncanonical spelling only after seeing one. Most nodes use
/// lowercase ASCII names and require no additional index or allocation.
#[derive(Default)]
pub(crate) struct Spellings(Option<std::collections::HashMap<String, String>>);

impl Spellings {
    pub(crate) fn replace_variant<V>(&mut self, map: &mut IndexMap<String, V>, name: &str) {
        let key = normalize(name);
        if self.0.is_none() && matches!(key, Cow::Borrowed(_)) {
            return;
        }
        let names = self
            .0
            .get_or_insert_with(|| map.keys().map(|k| (k.clone(), k.clone())).collect());
        let previous = names.insert(key.into_owned(), name.to_owned());
        if let Some(old) = previous.filter(|old| old != name) {
            map.shift_remove(&old);
        }
    }
}

impl<K: Eq> indexmap::Equivalent<Key<String, K>> for Key<Cow<'_, str>, &K> {
    fn equivalent(&self, stored: &Key<String, K>) -> bool {
        match (self, stored) {
            (Key::Text(a), Key::Text(b)) => a.as_ref() == b.as_str(),
            (Key::Other(a), Key::Other(b)) => *a == b,
            _ => false,
        }
    }
}

impl<S: AsRef<str>, K> Key<S, K> {
    fn normalized(&self) -> Key<Cow<'_, str>, &K> {
        match self {
            Key::Text(name) => Key::Text(normalize(name.as_ref())),
            Key::Other(key) => Key::Other(key),
        }
    }
}

type Entries<V, K> = IndexMap<Key<String, K>, (Key<String, K>, V)>;

pub struct CaseInsensitiveMap<V, K = ()>(Entries<V, K>);

impl<V, K: Clone + Eq + Hash> CaseInsensitiveMap<V, K> {
    pub fn set(&mut self, key: Key<String, K>, value: V) {
        let normalized = match key.normalized() {
            Key::Text(text) => Key::Text(text.into_owned()),
            Key::Other(other) => Key::Other(other.clone()),
        };
        // Map.set replaces the previous spelling and moves it to the end.
        self.0.shift_remove(&normalized);
        self.0.insert(normalized, (key, value));
    }

    pub fn get<S: AsRef<str>>(&self, key: Key<S, K>) -> Option<&V> {
        self.0.get(&key.normalized()).map(|(_, v)| v)
    }

    pub fn has<S: AsRef<str>>(&self, key: Key<S, K>) -> bool {
        self.0.contains_key(&key.normalized())
    }

    pub fn delete<S: AsRef<str>>(&mut self, key: Key<S, K>) -> bool {
        self.0.shift_remove(&key.normalized()).is_some()
    }

    pub fn entries(&self) -> impl ExactSizeIterator<Item = &(Key<String, K>, V)> {
        self.0.values()
    }
}

impl<V, K: Clone + Eq + Hash> FromIterator<(Key<String, K>, V)> for CaseInsensitiveMap<V, K> {
    fn from_iter<I: IntoIterator<Item = (Key<String, K>, V)>>(iter: I) -> Self {
        let mut map = Self(IndexMap::new());
        for (key, value) in iter {
            map.set(key, value);
        }
        map
    }
}

impl Tree {
    /// A logical view only. Physical locations in the inventory stay exact.
    pub fn child_index(&self, parent: &str) -> CaseInsensitiveMap<&Node> {
        self.inventory
            .iter()
            .filter_map(|(location, node)| {
                let (owner, _) = location
                    .rsplit_once("/node_modules/")
                    .or_else(|| location.strip_prefix("node_modules/").map(|s| ("", s)))?;
                (owner == parent).then(|| (Key::Text(node.name.clone()), node))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::Key::{Other, Text};
    use super::*;

    #[derive(Debug, Clone, Copy, Eq, PartialEq, Hash)]
    enum Identity {
        Null,
        Undefined,
        Nan,
        Zero,
        Object(usize),
        Symbol(usize),
    }

    use Identity::*;

    fn exercise(constructor: bool) {
        let entries = [
            (Text("a".to_owned()), "a"),
            (Other(Null), "null"),
            (Other(Object(1)), "a:1"),
            (Text("A".to_owned()), "A"),
        ];
        let mut map: CaseInsensitiveMap<_, Identity> = if constructor {
            entries.clone().into_iter().collect()
        } else {
            let mut map = CaseInsensitiveMap::from_iter([]);
            for (key, value) in entries.clone() {
                map.set(key, value);
                assert!(map.has(Text("a")));
                assert!(map.has(Text("A")));
            }
            map
        };
        let ordered: Vec<_> = map.entries().cloned().collect();
        assert_eq!(ordered, entries[1..]);
        assert!(map.has(Text("a")));
        assert!(map.has(Text("A")));
        assert_eq!(map.get(Text("a")), Some(&"A"));
        assert!(map.delete(Text("a")));
        assert!(!map.has(Text("a")));
        assert!(!map.has(Text("A")));
        assert_eq!(map.get(Text("A")), None);
    }

    #[test]
    fn constructor() {
        exercise(true);
    }

    #[test]
    fn after_constructor() {
        exercise(false);
    }

    #[test]
    fn distinct_identities() {
        let mut map = CaseInsensitiveMap::from_iter([
            (Other(Undefined), "this is not defined"),
            (Other(Nan), "this is not a number"),
            (Text("NaN".to_owned()), "this is a string"),
            (Text("nan".to_owned()), "this is a quieter string"),
        ]);
        assert!(!map.delete(Text("foo")));
        assert!(map.delete(Text("NAN")));
        let remaining: Vec<_> = map.entries().cloned().collect();
        assert_eq!(
            remaining,
            [
                (Other(Undefined), "this is not defined"),
                (Other(Nan), "this is not a number")
            ]
        );
    }

    #[test]
    fn unicode_normalization() {
        for (key, equivalent) in [
            ("@scope/package-name_1.0", "@SCOPE/PACKAGE-NAME_1.0"),
            ("caf\u{e9}", "cafe\u{301}"),
            ("\u{212a}", "k"),
            ("\u{fb03}", "ffi"),
            ("\u{ff21}", "a"),
            ("\u{1d400}", "a"),
            ("\u{130}", "i\u{307}"),
        ] {
            let entry = (Text(key.to_owned()), 1);
            let mut map: CaseInsensitiveMap<_> = [entry].into_iter().collect();
            assert_eq!(map.get(Text(equivalent)), Some(&1));
            assert!(map.has(Text(equivalent)));
            let replacement = Text(equivalent.to_owned());
            map.set(replacement.clone(), 2);
            assert_eq!(map.entries().len(), 1);
            assert_eq!(map.get(Text(key)), Some(&2));
            assert_eq!(map.entries().next(), Some(&(replacement, 2)));
            assert!(map.delete(Text(key)));
            assert!(!map.has(Text(equivalent)));
        }
    }

    #[test]
    fn empty_keys_and_values() {
        for key in [
            Text(String::new()),
            Text("\0".to_owned()),
            Other(Undefined),
            Other(Null),
            Other(Nan),
            Other(Zero),
            Other(Object(0)),
            Other(Symbol(0)),
        ] {
            let mut map = CaseInsensitiveMap::from_iter([(key.clone(), None::<usize>)]);
            assert!(map.has(key.clone()));
            assert_eq!(map.get(key.clone()), Some(&None));
            assert!(map.delete(key.clone()));
            assert!(!map.has(key));
        }
    }

    #[test]
    fn canonical_ascii() {
        let name = "@scope/package-name_1.0";
        let missing = "@scope/missing-package_2.0";
        let upper = "@SCOPE/PACKAGE-NAME_1.0";
        let unicode = "caf\u{e9}";
        let mut map: CaseInsensitiveMap<usize> = CaseInsensitiveMap::from_iter([]);
        NORMALIZED.with_borrow_mut(Vec::clear);
        let count = || NORMALIZED.with_borrow(Vec::len);
        map.set(Text(name.to_owned()), 1);
        assert_eq!(count(), 0);
        assert_eq!(map.get(Text(name)), Some(&1));
        assert_eq!(count(), 0);
        assert_eq!(map.get(Text(missing)), None);
        assert_eq!(count(), 0);
        assert_eq!(map.get(Text(upper)), Some(&1));
        assert_eq!(count(), 1);
        assert_eq!(map.get(Text(unicode)), None);
        let calls = NORMALIZED.take();
        let expected = [
            (upper.to_owned(), upper.to_owned()),
            (unicode.to_owned(), "cafe\u{301}".to_owned()),
        ];
        assert_eq!(calls, expected);
        assert!(matches!(normalize(name), Cow::Borrowed(_)));
        assert!(matches!(normalize(missing), Cow::Borrowed(_)));
        assert!(matches!(normalize(upper), Cow::Owned(_)));
        assert!(matches!(normalize(unicode), Cow::Owned(_)));
    }
}

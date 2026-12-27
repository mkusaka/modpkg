//! Location map with secondary indexes, ported from lib/inventory.js.
use crate::Node;
use indexmap::{IndexMap, IndexSet};
use std::{collections::HashMap, sync::Arc};

type Values = IndexMap<Option<Arc<str>>, Locations>;

/// Match the owned index key without allocating a string on each lookup.
#[derive(Hash)]
struct Lookup<'a>(Option<&'a str>);

impl indexmap::Equivalent<Option<Arc<str>>> for Lookup<'_> {
    fn equivalent(&self, other: &Option<Arc<str>>) -> bool {
        self.0 == other.as_deref()
    }
}

// Most names and real paths have exactly one entry. Allocate a full ordered
// set only for shared keys, and release it when a removal leaves one member.
#[derive(Debug)]
enum Locations {
    One(Arc<str>),
    Many(Box<IndexSet<Arc<str>>>),
}

impl Locations {
    fn insert(&mut self, location: &Arc<str>) {
        match self {
            Self::One(old) if old != location => {
                *self = Self::Many(Box::new(IndexSet::from([old.clone(), location.clone()])));
            }
            Self::Many(entries) => {
                entries.insert(location.clone());
            }
            Self::One(_) => {}
        }
    }

    fn remove_last(&mut self, location: &str) -> bool {
        match self {
            Self::One(old) => old.as_ref() == location,
            Self::Many(entries) => {
                if entries.shift_remove(location) && entries.len() == 1 {
                    *self = Self::One(entries.pop().unwrap());
                }
                false
            }
        }
    }

    fn iter(&self) -> impl Iterator<Item = &Arc<str>> {
        let (one, many) = match self {
            Self::One(location) => (Some(location), None),
            Self::Many(entries) => (None, Some(entries.as_ref())),
        };
        one.into_iter().chain(many.into_iter().flatten())
    }
}

#[derive(Default, Debug)]
pub struct Inventory {
    pub(crate) nodes: IndexMap<String, Node>,
    indexes: HashMap<&'static str, Values>,
}

impl Inventory {
    pub const PRIMARY_KEY: &str = "location";
    pub const INDEXES: [&'static str; 5] =
        ["name", "license", "funding", "realpath", "packageName"];

    pub fn get(&self, location: &str) -> Option<&Node> {
        self.nodes.get(location)
    }

    pub fn iter(&self) -> impl ExactSizeIterator<Item = (&str, &Node)> {
        self.nodes.iter().map(|(k, n)| (k.as_str(), n))
    }

    fn key<'a>(node: &'a Node, key: &str) -> Option<&'a str> {
        let package = &node.package;
        match key {
            "name" => Some(&node.name),
            "packageName" => Some(node.package_name()),
            "realpath" => Some(node.target.as_deref().unwrap_or(&node.location)),
            "license" => {
                let license = [
                    &package["license"],
                    &package["licence"],
                    &package["licenses"][0],
                    &package["licences"][0],
                ]
                .into_iter()
                .find(|value| !value.is_null())?;
                license.as_str().or_else(|| license["type"].as_str())
            }
            "funding" => package["funding"]
                .as_str()
                .or_else(|| package["funding"]["url"].as_str()),
            _ => None,
        }
    }

    /// Match a snapshot rather than just its primary key. A stale graph
    /// reference cannot remove the replacement at the same location.
    pub fn has(&self, node: &Node) -> bool {
        self.get(&node.location) == Some(node)
    }

    pub fn delete_node(&mut self, node: &Node) -> Option<Node> {
        if !self.has(node) {
            return None;
        }
        self.delete(&node.location)
    }

    pub fn add(&mut self, node: Node) {
        if self.has(&node) {
            return;
        }
        self.delete(&node.location);
        // Intern strings within this node's secondary indexes. No process-wide
        // pool retains paths or names once their last index entry is gone.
        let location = Arc::<str>::from(node.location.as_str());
        let name = Arc::<str>::from(node.name.as_str());
        for key in Self::INDEXES {
            let value = Self::key(&node, key);
            let index = self.indexes.entry(key).or_default();
            if let Some(existing) = index.get_mut(&Lookup(value)) {
                existing.insert(&location);
                continue;
            }
            let owned = value.map(|v| {
                if v == location.as_ref() {
                    location.clone()
                } else if v == name.as_ref() {
                    name.clone()
                } else {
                    Arc::from(v)
                }
            });
            index.insert(owned, Locations::One(location.clone()));
        }
        self.nodes.insert(node.location.clone(), node);
    }

    pub fn delete(&mut self, location: &str) -> Option<Node> {
        let node = self.nodes.shift_remove(location)?;
        for (key, values) in &mut self.indexes {
            let value = Lookup(Self::key(&node, key));
            if values
                .get_mut(&value)
                .is_some_and(|set| set.remove_last(location))
            {
                values.shift_remove(&value);
            }
        }
        Some(node)
    }

    pub fn values(&self, key: &str) -> impl Iterator<Item = Option<&str>> {
        self.indexes
            .get(key)
            .into_iter()
            .flat_map(|m| m.keys().map(Option::as_deref))
    }

    pub fn query(&self, key: &str, value: Option<&str>) -> impl Iterator<Item = &Node> {
        self.indexes
            .get(key)
            .and_then(|m| m.get(&Lookup(value)))
            .into_iter()
            .flat_map(Locations::iter)
            .map(|location| &self.nodes[location.as_ref()])
    }
}

//! Location map with secondary indexes, ported from lib/inventory.js.
use crate::Node;
use indexmap::{IndexMap, IndexSet};
use std::collections::HashMap;

type Values = IndexMap<Option<String>, IndexSet<String>>;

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
        for key in Self::INDEXES {
            let value = Self::key(&node, key).map(str::to_owned);
            self.indexes
                .entry(key)
                .or_default()
                .entry(value)
                .or_default()
                .insert(node.location.clone());
        }
        self.nodes.insert(node.location.clone(), node);
    }

    pub fn delete(&mut self, location: &str) -> Option<Node> {
        let node = self.nodes.shift_remove(location)?;
        for (key, values) in &mut self.indexes {
            let value = Self::key(&node, key).map(str::to_owned);
            if let Some(set) = values.get_mut(&value) {
                set.shift_remove(location);
                if set.is_empty() {
                    values.shift_remove(&value);
                }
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
            .and_then(|m| m.get(&value.map(str::to_owned)))
            .into_iter()
            .flatten()
            .map(|location| &self.nodes[location])
    }
}

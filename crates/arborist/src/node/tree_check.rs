//! On-demand structural diagnostics from Arborist lib/tree-check.js.
//! Keep observations out of the install graph. This lets callers compare a
//! physical scan or an in-progress move to the inventory without mutating it.
use crate::{Inventory, Node, Tree};
use indexmap::IndexMap;
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
    fmt,
    path::{Path, PathBuf},
    ptr,
};

impl Tree {
    pub fn is_project_root(&self, node: &Node) -> bool {
        let Some(root) = self.root() else {
            return false;
        };
        ptr::eq(node, root)
            || root
                .target
                .as_deref()
                .and_then(|loc| self.inventory.get(loc))
                .is_some_and(|target| ptr::eq(target, node))
    }

    pub fn parent_of(&self, location: &str) -> Option<&Node> {
        let node = self.inventory.get(location)?;
        self.inventory.get(node.in_node_modules()?)
    }

    /// A filesystem parent is the nearest physical ancestor when there is
    /// no direct package parent. It need not be the immediate directory.
    pub fn fs_parent_of(&self, location: &str) -> Option<&Node> {
        if self.parent_of(location).is_some() {
            return None;
        }
        self.ancestry(location).nth(1)
    }

    /// Node.fsTop follows only filesystem parents. An installed child
    /// starts its own filesystem tree even if its owner is a workspace.
    pub fn fs_top_node(&self, location: &str) -> Option<&Node> {
        let mut node = self.inventory.get(location)?;
        // A dummy lookup directory is a package parent. The nearest
        // inventoried ancestor beyond it is not this node's fsParent.
        while self.lookup_parent_slot(node).is_none() {
            let Some(parent) = self.fs_parent_of(&node.location) else {
                break;
            };
            node = parent;
        }
        Some(node)
    }

    pub fn global_top(&self, location: &str, global: bool) -> bool {
        global
            && self
                .parent_of(location)
                .is_some_and(|parent| self.is_project_root(parent))
    }

    pub fn top_node(&self, location: &str, global: bool) -> Option<&Node> {
        let mut node = self.inventory.get(location)?;
        while let Some(parent) = self.parent_of(&node.location) {
            if global && self.is_project_root(parent) {
                break;
            }
            node = parent;
        }
        Some(node)
    }

    /// Disabled checks perform only the original lookup.
    pub fn check_tree(
        &self,
        base: &Path,
        location: &str,
        debug: bool,
        check_unreachable: bool,
    ) -> Result<Option<&Node>, TreeCheckError> {
        if !debug {
            return Ok(self.inventory.get(location));
        }
        TreeCheck::new(self, base).check(location, check_unreachable)
    }
}

#[derive(Debug)]
pub struct TreeCheckError {
    pub metadata: Value,
}

impl fmt::Display for TreeCheckError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.metadata["message"].as_str().unwrap_or("tree check"))
    }
}

impl std::error::Error for TreeCheckError {}

pub struct Observation<'a> {
    pub owner: &'a Tree,
    pub node: &'a Node,
    pub path: PathBuf,
    pub realpath: PathBuf,
    /// A detached subtree may still hold a prior inventory during adoption.
    pub inventory: Option<&'a Inventory>,
}

type Relations<'a> = HashMap<&'a str, Vec<(&'static str, &'a str)>>;

pub struct TreeCheck<'a> {
    tree: &'a Tree,
    records: IndexMap<&'a str, Observation<'a>>,
    relations: Relations<'a>,
}

fn absolute(base: &Path, location: &str) -> PathBuf {
    if location.is_empty() {
        base.to_owned()
    } else {
        base.join(location)
    }
}

impl<'a> TreeCheck<'a> {
    pub fn new(tree: &'a Tree, base: &Path) -> Self {
        let mut records = IndexMap::new();
        let mut relations = Relations::new();
        for (key, node) in tree.inventory.iter() {
            let loc = node.location.as_str();
            let real = node.target.as_deref().unwrap_or(loc);
            records.insert(
                key,
                Observation {
                    owner: tree,
                    node,
                    path: absolute(base, loc),
                    realpath: absolute(base, real),
                    inventory: None,
                },
            );
            // A stray key on its own cannot create a child relationship.
            if key != loc {
                continue;
            }
            let parent = tree.parent_of(key);
            if let Some(owner) = parent.or_else(|| tree.fs_parent_of(key)) {
                let (up, down) = if parent.is_some() {
                    ("parent", "children")
                } else {
                    ("fsParent", "fsChildren")
                };
                relations
                    .entry(key)
                    .or_default()
                    .push((up, &owner.location));
                let children = relations.entry(&owner.location).or_default();
                children.push((down, key));
            }
            if let Some(to) = node.target.as_deref() {
                relations.entry(key).or_default().push(("target", to));
                relations.entry(to).or_default().push(("linksIn", key));
            }
        }
        // lib/tree-check.js always checks parents before descendants and
        // package children before filesystem children. Preserve insertion
        // order within each group, regardless of lockfile key order.
        for adjacent in relations.values_mut() {
            adjacent.sort_by_key(|&(kind, _)| match kind {
                "parent" => 0,
                "fsParent" => 1,
                "target" => 2,
                "children" => 3,
                "fsChildren" => 4,
                _ => 5, // linksIn
            });
        }
        Self {
            tree,
            records,
            relations,
        }
    }

    /// Replace observations while retaining the original tree relationships.
    pub fn observation_mut(&mut self, location: &str) -> Option<&mut Observation<'a>> {
        self.records.get_mut(location)
    }

    pub fn check(
        &self,
        location: &str,
        check_unreachable: bool,
    ) -> Result<Option<&'a Node>, TreeCheckError> {
        let Some(start) = self.records.get(location) else {
            return Ok(None);
        };
        let Some(root) = self.records.get("") else {
            return Ok(Some(start.node));
        };
        let mut log = vec![json!(["START TREE CHECK", start.path])];
        let mut seen = HashSet::new();
        let mut pending = vec![(location, start, "self")];
        while let Some((key, via, kind)) = pending.pop() {
            let first = seen.insert(key);
            let visited = format!("seen={}", !first);
            log.push(json!(["CHECK", key, via.node.location, kind, visited]));
            if !first {
                continue;
            }
            let Some(record) = self.records.get(key) else {
                return Err(TreeCheckError {
                    metadata: json!({
                        "name":"Error","message":"not in inventory","location":key,
                        "tree":start.path,"root":root.path,"via":via.path,"viaType":kind,"log":log
                    }),
                });
            };
            if let Err((message, mut metadata)) = self.validate(record, root) {
                metadata["name"] = "Error".into();
                metadata["message"] = message.into();
                metadata["node"] = json!(record.path);
                metadata["realpath"] = json!(record.realpath);
                metadata["tree"] = json!(start.path);
                metadata["root"] = json!(root.path);
                metadata["via"] = json!(via.path);
                metadata["viaType"] = kind.into();
                metadata["log"] = Value::Array(log);
                return Err(TreeCheckError { metadata });
            }
            if let Some(adjacent) = self.relations.get(key) {
                for &(relation, next) in adjacent.iter().rev() {
                    pending.push((next, record, relation));
                }
            }
        }
        if check_unreachable {
            for (&key, record) in &self.records {
                if !seen.contains(key) && !ptr::eq(record.node, root.node) {
                    return Err(TreeCheckError {
                        metadata: json!({
                            "name":"Error","message":"unreachable in inventory",
                            "node":record.path,"realpath":record.realpath,
                            "location":record.node.location,"root":root.path,
                            "tree":start.path,"log":log
                        }),
                    });
                }
            }
        }
        Ok(Some(start.node))
    }

    fn validate(
        &self,
        record: &Observation<'_>,
        root: &Observation<'_>,
    ) -> Result<(), (&'static str, Value)> {
        let node = record.node;
        let is_root = ptr::eq(node, root.node);
        if !is_root && node.location.is_empty() {
            return Err(("double root", json!({})));
        }
        if !ptr::eq(self.tree, record.owner) {
            return Err(("node from other root in tree", json!({})));
        }
        if !is_root {
            let nested = record.inventory.filter(|i| i.iter().next().is_some());
            if let Some(inventory) = nested {
                let pairs: Vec<_> = inventory
                    .iter()
                    .map(|(loc, _)| (absolute(&record.path, loc), loc))
                    .collect();
                let info = json!({"inventory":pairs});
                return Err(("non-root has non-zero inventory", info));
            }
            let current = self.tree.inventory.get(&node.location);
            if current.is_none_or(|stored| !ptr::eq(stored, node)) {
                return Err(("not in inventory", json!({})));
            }
        }
        if self.tree.parent_of(&node.location).is_some() && !self.tree.is_global_top(node) {
            let edges: Vec<_> = node
                .edges_out
                .values()
                .filter(|edge| edge.dev())
                .map(|edge| {
                    let error = self.tree.edge_error(edge);
                    json!(["dev", edge.name, edge.spec, error])
                })
                .collect();
            if !edges.is_empty() {
                return Err(("dev edges on non-top node", json!({"devEdges":edges})));
            }
        }
        if !is_root && record.path == root.path && root.node.target.is_none() {
            return Err(("node with same path as root", json!({})));
        }
        if node.target.is_none() && record.path != record.realpath {
            return Err(("non-link with mismatched path/realpath", json!({})));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;

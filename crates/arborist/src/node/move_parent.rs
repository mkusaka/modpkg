//! Move a physical package and reindex the graph without moving files.
use crate::{Error, Node, Tree};
use std::collections::HashMap;

fn under(path: &str, base: &str) -> bool {
    path == base || path.strip_prefix(base).is_some_and(|s| s.starts_with('/'))
}

#[derive(Default)]
struct Branch<'a> {
    links: Vec<&'a Node>,
    fs_children: Vec<&'a Node>,
    children: Vec<&'a Node>,
}

impl Tree {
    // Node._changePath refreshes incoming links first, then fsChildren
    // and package children, and finally re-adds the node itself. Retain
    // the relative order of all inventory entries outside the move.
    pub(super) fn refresh_order<'a>(&'a self, moved: &'a Node) -> Result<Vec<&'a Node>, Error> {
        let mut order = Vec::with_capacity(self.inventory.iter().len());
        let mut branches = HashMap::<&str, Branch<'_>>::new();
        let base = moved.location.as_str();
        for (path, node) in self.inventory.iter() {
            if path == base {
                continue;
            }
            if under(path, base) {
                if let Some(parent) = self.parent_of(path) {
                    let branch = branches.entry(&parent.location).or_default();
                    branch.children.push(node);
                } else if let Some(parent) = self.fs_parent_of(path) {
                    let branch = branches.entry(&parent.location).or_default();
                    branch.fs_children.push(node);
                } else {
                    return Err(Error::new("EINVALIDLOCATION", path));
                }
            } else if let Some(target) = node.target.as_deref().filter(|s| under(s, base)) {
                if self.inventory.get(target).is_some() {
                    branches.entry(target).or_default().links.push(node);
                } else {
                    order.push(node);
                }
            } else {
                order.push(node);
            }
        }
        let mut stack = vec![moved];
        while let Some(node) = stack.pop() {
            if let Some(branch) = branches.remove(node.location.as_str()) {
                order.extend(branch.links);
                stack.push(node);
                stack.extend(branch.children.into_iter().rev());
                stack.extend(branch.fs_children.into_iter().rev());
            } else {
                order.push(node);
            }
        }
        if order.len() != self.inventory.iter().len() {
            return Err(Error::new("EINVALIDLOCATION", base));
        }
        Ok(order)
    }

    /// Set a physical ancestor (fsParent) or a direct node_modules parent.
    /// A link as parent always refers to its target. Return the new graph key.
    pub fn move_node(
        &mut self,
        location: &str,
        parent: &str,
        in_modules: bool,
    ) -> Result<String, Error> {
        let get = |key: &str| {
            self.inventory
                .get(key)
                .ok_or_else(|| Error::new("ENOENT", key))
        };
        let node = get(location)?;
        let owner = get(parent)?;
        let base = owner.target.as_deref().unwrap_or(parent);
        if location.is_empty() || under(base, location) || get(base)?.target.is_some() {
            return Err(Error::new("EINVALIDLOCATION", location));
        }
        if !in_modules
            && self
                .fs_parent_of(location)
                .is_some_and(|n| n.location == base)
        {
            return Ok(location.to_owned());
        }
        let mut dest = String::new();
        if !base.is_empty() {
            dest.push_str(base);
            dest.push('/');
        }
        if in_modules {
            dest.push_str("node_modules/");
        }
        dest.push_str(&node.name);
        if dest == location {
            return Ok(dest);
        }
        if under(&dest, location) || self.inventory.iter().any(|(path, _)| under(path, &dest)) {
            return Err(Error::new("EEXIST", dest));
        }

        let relocate = |path: &mut String| {
            if under(path, location) {
                path.replace_range(..location.len(), &dest);
            }
        };
        let mut next = self.inventory.empty_sibling();
        for old in self.refresh_order(node)? {
            let mut item = old.clone();
            relocate(&mut item.location);
            if let Some(target) = &mut item.target {
                relocate(target);
                if under(target, &item.location) {
                    return Err(Error::new("EINVALIDLOCATION", &item.location));
                }
            }
            for edge in item.edges_out.values_mut() {
                edge.from.clone_from(&item.location);
            }
            next.add(item);
        }
        let previous = std::mem::replace(&mut self.inventory, next);
        if let Err(err) = self.reload_edges() {
            self.inventory = previous;
            return Err(err);
        }
        Ok(dest)
    }
}

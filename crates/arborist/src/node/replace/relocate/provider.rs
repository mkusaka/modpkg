//! Explicit provider replacement (Arborist Node.replace and replaceWith).
use super::{check_location, inside, join, node_at, Move};
use crate::{Error, Inventory, Node, Tree};

fn as_root(node: &Node) -> Result<Node, Error> {
    let mut root = Node::new("", node.package.clone())?;
    root.errors.clone_from(&node.errors);
    Ok(root)
}

impl Tree {
    /// Promote an existing dependency over another compatible leaf. Require
    /// the caller to opt into replacement rather than silently clobbering
    /// the destination in reparent(). Links carried by the promoted subtree
    /// retain their realpaths even if they now resolve to their own ancestor.
    pub fn replace_with_child(&mut self, location: &str, from: &str) -> Result<Node, Error> {
        let old = node_at(self, location)?;
        let new = node_at(self, from)?;
        if location == from
            || old.in_node_modules().is_none()
            || new.in_node_modules().is_none()
            || old.target.is_some()
            || new.target.is_some()
            || self.is_workspace(old)
            || self
                .links_in(location)
                .iter()
                .any(|link| !inside(&link.node().location, from))
            || !self.can_replace_with(location, new, &[])
        {
            return Err(Error::new("EINVALIDREPLACEMENT", location));
        }
        let mut edit = Move::plan_into(self, self, from, location, true)?;
        edit.before.push(old.clone());
        for node in &mut edit.after {
            if node.target.as_deref() == Some(location) {
                node.package.clone_from(&new.package);
                node.version.clone_from(&new.version);
            }
        }
        let detached = as_root(old)?;
        edit.apply(self)?;
        Ok(detached)
    }

    /// Replace one installed node with a detached node. The old node and
    /// its filesystem children form a separate inventory. Dependency
    /// children belong to the new provider, including a link's target.
    pub fn replace_node(&mut self, location: &str, replacement: Node) -> Result<Inventory, Error> {
        let old = node_at(self, location)?;
        if !self.can_replace_with(location, &replacement, &[])
            || self.is_workspace(old)
            || !self.links_in(location).is_empty()
            || old.package.get("workspaces").is_some()
            || replacement.package.get("workspaces").is_some()
        {
            return Err(Error::new("EINVALIDREPLACEMENT", location));
        }
        if !location.is_empty() {
            check_location(location)?;
        }
        let mut detached = Inventory::default();
        detached.add(as_root(old)?);
        let mut edit = Move {
            before: vec![old.clone()],
            after: Vec::new(),
        };
        let mut next = Node::new(location, replacement.package)?;
        next.errors = replacement.errors;
        if let Some(path) = replacement.target {
            check_location(&path)?;
            let target = node_at(self, &path)?;
            if location.is_empty()
                || old.target.is_some()
                || inside(&path, location)
                || inside(location, &path)
                || target.target.is_some()
                || target.package != next.package
                || target.in_node_modules().is_some()
                || !target.edges_in.is_empty()
                || !self.links_in(&path).is_empty()
                || self.is_workspace(target)
            {
                return Err(Error::new("EINVALIDREPLACEMENT", path));
            }
            next.target = Some(path);
            next.edges_out.clear();
        }
        if let Some(path) = &old.target {
            let target = node_at(self, path)?;
            let shared = self.links_in(path).len() != 1 || !target.edges_in.is_empty();
            let populated = self
                .inventory
                .iter()
                .any(|(loc, _)| loc != path.as_str() && inside(loc, path));
            if path.is_empty()
                || shared
                || populated
                || target.target.is_some()
                || target.in_node_modules().is_some()
                || self.is_workspace(target)
            {
                return Err(Error::new("EINVALIDREPLACEMENT", path));
            }
            edit.before.push(target.clone());
        }
        let prefix = join(location, "");
        for (loc, child) in self.inventory.iter() {
            let Some(relative) = loc.strip_prefix(&prefix).filter(|s| !s.is_empty()) else {
                continue;
            };
            let dependency = relative.starts_with("node_modules/");
            if dependency && next.target.is_none() {
                continue;
            }
            if child.target.is_some() || !self.links_in(loc).is_empty() || self.is_workspace(child)
            {
                return Err(Error::new("EINVALIDREPLACEMENT", loc));
            }
            edit.before.push(child.clone());
            if let Some(path) = next.target.as_deref().filter(|_| dependency) {
                let to = join(path, relative);
                check_location(&to)?;
                if self.inventory.get(&to).is_some() {
                    return Err(Error::new("EEXIST", to));
                }
                let mut moved = child.clone();
                for edge in moved.edges_out.values_mut() {
                    edge.from.clone_from(&to);
                    edge.reset_override(&moved.package);
                }
                moved.location = to;
                edit.after.push(moved);
            } else {
                detached.add(Node::new(relative, child.package.clone())?);
            }
        }
        edit.after.push(next);
        edit.apply(self)?;
        Ok(detached)
    }
}

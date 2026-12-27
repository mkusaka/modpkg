//! Move a physical package and reindex the graph without moving files.
use crate::{Error, Tree};

fn under(path: &str, base: &str) -> bool {
    path == base || path.strip_prefix(base).is_some_and(|s| s.starts_with('/'))
}

impl Tree {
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

        // Build the replacement in original inventory order. This also
        // reindexes links whose targets move but whose locations do not.
        let relocate = |path: &mut String| {
            if under(path, location) {
                path.replace_range(..location.len(), &dest);
            }
        };
        let mut next = self.inventory.empty_sibling();
        for (_, old) in self.inventory.iter() {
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

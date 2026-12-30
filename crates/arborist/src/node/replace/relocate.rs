//! In-memory parent changes from Arborist lib/node.js. Stage the complete
//! subtree and any incoming links before updating either inventory.
mod provider;
use crate::{Error, Node, Tree};

fn inside(path: &str, root: &str) -> bool {
    path.strip_prefix(root)
        .is_some_and(|tail| tail.is_empty() || tail.starts_with('/'))
}

fn check_location(location: &str) -> Result<(), Error> {
    if location.split('/').any(|part| {
        matches!(part, "" | "." | "..")
            || part.contains(['\\', ':', '\0'])
            || part.ends_with([' ', '.'])
    }) {
        return Err(Error::new("EINVALIDLOCATION", location));
    }
    Ok(())
}

fn join(parent: &str, child: &str) -> String {
    if parent.is_empty() {
        child.into()
    } else {
        format!("{parent}/{child}")
    }
}

fn node_at<'a>(tree: &'a Tree, loc: &str) -> Result<&'a Node, Error> {
    tree.inventory
        .get(loc)
        .ok_or_else(|| Error::new("ENOENT", loc))
}

fn physical_parent<'a>(tree: &'a Tree, location: &str) -> Result<&'a str, Error> {
    let parent = node_at(tree, location)?;
    let Some(target) = parent.target.as_deref() else {
        return Ok(&parent.location);
    };
    let target = node_at(tree, target)?;
    if target.target.is_some() {
        return Err(Error::new("EINVALIDLOCATION", location));
    }
    Ok(&target.location)
}

fn destination(tree: &Tree, parent: &str, relative: &str) -> Result<String, Error> {
    let base = physical_parent(tree, parent)?;
    let location = join(base, relative);
    check_location(&location)?;
    let mut ancestor = location.as_str();
    while let Some((prefix, _)) = ancestor.rsplit_once('/') {
        let node = tree.inventory.get(prefix);
        if node.is_some_and(|n| n.target.is_some()) {
            return Err(Error::new("EINVALIDLOCATION", prefix));
        }
        ancestor = prefix;
    }
    Ok(location)
}

struct Move {
    before: Vec<Node>,
    after: Vec<Node>,
}

impl Move {
    fn plan(source: &Tree, target: &Tree, from: &str, to: &str) -> Result<Self, Error> {
        Self::plan_into(source, target, from, to, false)
    }

    fn plan_into(
        source: &Tree,
        target: &Tree,
        from: &str,
        to: &str,
        replacing: bool,
    ) -> Result<Self, Error> {
        check_location(from)?;
        check_location(to)?;
        let transfer = !std::ptr::eq(source, target);
        if !transfer && inside(to, from) {
            return Err(Error::new("EINVALIDLOCATION", to));
        }
        if target
            .inventory
            .iter()
            .any(|(path, _)| inside(path, to) && (!replacing || path != to))
        {
            return Err(Error::new("EEXIST", to));
        }
        let mut before = Vec::new();
        let mut after = Vec::new();
        let branch = node_at(source, from)?;
        for node in source.refresh_order(branch)? {
            let loc = node.location.as_str();
            let moving = inside(loc, from);
            let linked = node.target.as_deref().is_some_and(|p| inside(p, from));
            if !moving && !linked {
                continue;
            }
            // A cross-project transfer cannot leave dangling links or
            // accidentally adopt the other project's provider at that path.
            if transfer && node.target.is_some() && moving != linked {
                return Err(Error::new("EINVALIDLOCATION", loc));
            }
            if source.is_workspace(node) || source.is_project_root(node) {
                return Err(Error::new("EINVALIDLOCATION", loc));
            }
            before.push(node.clone());
            let mut next = node.clone();
            if moving {
                next.location = format!("{to}{}", &loc[from.len()..]);
                check_location(&next.location)?;
                if node.in_node_modules().is_none()
                    && next.in_node_modules().is_some()
                    && next.target.is_none()
                {
                    // A former top may have development edges, including
                    // dev specs shadowing ordinary production declarations.
                    next.edges_out.clear();
                    next.load_deps()?;
                }
                for edge in next.edges_out.values_mut() {
                    edge.from.clone_from(&next.location);
                    edge.reset_override(&next.package);
                }
            }
            if let Some(path) = node.target.as_deref().filter(|_| linked) {
                next.target = Some(format!("{to}{}", &path[from.len()..]));
            }
            after.push(next);
        }
        Ok(Self { before, after })
    }

    fn remove(tree: &mut Tree, nodes: &[Node]) {
        for node in nodes {
            tree.inventory.delete(&node.location);
        }
    }

    fn add(tree: &mut Tree, nodes: Vec<Node>) {
        for node in nodes {
            tree.inventory.add(node);
        }
    }

    fn apply(self, tree: &mut Tree) -> Result<(), Error> {
        Self::remove(tree, &self.before);
        let added: Vec<_> = self.after.iter().map(|n| n.location.clone()).collect();
        Self::add(tree, self.after);
        if let Err(error) = tree.reload_edges() {
            for key in added {
                tree.inventory.delete(&key);
            }
            Self::add(tree, self.before);
            tree.reload_edges()?;
            return Err(error);
        }
        Ok(())
    }
}

impl Tree {
    // Node.replace adopts the incoming spelling for a normalized child
    // slot. Move the old branch first to preserve its private children
    // and let replacement evaluate the old edges at their new paths.
    pub(crate) fn align_replacement_slot(&mut self, next: &Node) -> Result<(), Error> {
        let Some(parent) = next.in_node_modules() else {
            return Ok(());
        };
        let Some(old) = self.placement_child(parent, &next.name) else {
            return Ok(());
        };
        if old.location == next.location {
            return Ok(());
        }
        let mut edit = Move::plan(self, self, &old.location, &next.location)?;
        if next.target.is_some() || edit.before.iter().any(|node| node.target.is_some()) {
            return Err(Error::new("EINVALIDREPLACEMENT", &old.location));
        }
        let owner = edit
            .after
            .iter_mut()
            .find(|node| node.location == next.location)
            .ok_or_else(|| Error::new("ENOENT", &old.location))?;
        owner.name.clone_from(&next.name);
        edit.apply(self)
    }

    /// Change a dependency's parent, routing a link parent to its target.
    /// A populated destination requires a separate explicit replacement.
    pub fn reparent(&mut self, location: &str, parent: &str) -> Result<String, Error> {
        let node = node_at(self, location)?;
        if parent == location {
            return Ok(location.into());
        }
        if node.in_node_modules().is_none()
            && (self.links_in(location).is_empty() || self.fs_parent_of(location).is_none())
        {
            return Err(Error::new("EINVALIDLOCATION", location));
        }
        let relative = format!("node_modules/{}", node.name);
        let to = destination(self, parent, &relative)?;
        if to != location {
            Move::plan(self, self, location, &to)?.apply(self)?;
        }
        Ok(to)
    }

    pub fn reparent_fs(&mut self, location: &str, parent: &str) -> Result<String, Error> {
        node_at(self, location)?;
        if !location.is_empty() && parent == location {
            return Err(Error::new(
                "EINVALIDLOCATION",
                "setting node to its own fsParent",
            ));
        }
        if parent == location {
            return Ok(location.into());
        }
        let old = self
            .fs_parent_of(location)
            .ok_or_else(|| Error::new("EINVALIDLOCATION", location))?;
        let relative = location[old.location.len()..].trim_start_matches('/');
        let to = destination(self, parent, relative)?;
        if to != location {
            Move::plan(self, self, location, &to)?.apply(self)?;
        }
        Ok(to)
    }

    pub fn transfer_child(
        &mut self,
        location: &str,
        target: &mut Tree,
        parent: &str,
    ) -> Result<String, Error> {
        let node = node_at(self, location)?;
        if node.in_node_modules().is_none() {
            return Err(Error::new("EINVALIDLOCATION", location));
        }
        let relative = format!("node_modules/{}", node.name);
        let to = destination(target, parent, &relative)?;
        let staged = Move::plan(self, target, location, &to)?;
        Move::remove(self, &staged.before);
        let added: Vec<_> = staged.after.iter().map(|n| n.location.clone()).collect();
        Move::add(target, staged.after);
        if let Err(error) = self.reload_edges().and_then(|_| target.reload_edges()) {
            for key in added {
                target.inventory.delete(&key);
            }
            Move::add(self, staged.before);
            self.reload_edges()?;
            target.reload_edges()?;
            return Err(error);
        }
        Ok(to)
    }
}

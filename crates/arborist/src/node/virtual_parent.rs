//! Physical graph changes for Arborist Node.fsParent. No filesystem access.
use super::detached::DetachedNode;
use crate::{Error, Inventory, Node, Tree};
use std::path::Path;

/// A staged split holds the owner exclusively. Dropping it leaves the original
/// inventory (including index and edge order) intact. Only commit publishes
/// the detached graph and withdraws incoming links from the owner.
pub struct SubtreeSplit<'a> {
    owner: &'a mut Tree,
    remaining: Tree,
    detached: Tree,
}

impl SubtreeSplit<'_> {
    pub fn remaining(&self) -> &Tree {
        &self.remaining
    }

    pub fn detached(&self) -> &Tree {
        &self.detached
    }

    pub fn commit(self) -> Tree {
        self.owner.inventory = self.remaining.inventory;
        self.detached
    }
}

/// The temporary root of a link removed from its installed parent. Until
/// its target joins it, the link occupies the empty location in a separate
/// inventory. Like SubtreeSplit this is a staged graph edit, not a disk move.
pub struct LinkRootSplit<'a> {
    owner: &'a mut Tree,
    remaining: Tree,
    pending: Inventory,
    realpath: String,
}

impl LinkRootSplit<'_> {
    pub fn remaining(&self) -> &Tree {
        &self.remaining
    }

    pub fn inventory(&self) -> &Inventory {
        &self.pending
    }

    pub fn realpath(&self) -> &str {
        &self.realpath
    }

    /// Once the target has the same root, it replaces the unresolved
    /// link at location "". Keep all its children and their relative links.
    /// If rebasing would leave an outgoing link, publish neither change.
    pub fn adopt_target(mut self) -> Result<Tree, Error> {
        let branch = self.remaining.detach_subtree(&self.realpath)?.commit();
        self.owner.inventory = self.remaining.inventory;
        Ok(branch)
    }
}

fn suffix<'a>(path: &'a str, base: &str) -> Option<&'a str> {
    let tail = path.strip_prefix(base)?;
    if tail.is_empty() {
        Some("")
    } else {
        tail.strip_prefix('/')
    }
}

fn check_base(path: &str) -> Result<(), Error> {
    if path.split('/').any(|p| {
        matches!(p, "" | "." | "..") || p.contains(['\\', ':', '\0']) || p.ends_with([' ', '.'])
    }) {
        return Err(Error::new("EINVALIDLOCATION", path));
    }
    Ok(())
}

impl DetachedNode {
    /// Attach a node with a known physical path. A link as parent refers to
    /// its target. The project base and path are lexical graph coordinates.
    pub fn attach_fs(self, tree: &mut Tree, base: &Path, parent: &str) -> Result<String, Error> {
        let invalid = || Error::new("EINVALIDLOCATION", "setting fsParent improperly");
        let path = self.path().ok_or_else(invalid)?;
        let node = tree.inventory.get(parent).ok_or_else(invalid)?;
        let owner = node.target.as_deref().unwrap_or(parent).to_owned();
        let physical = tree.inventory.get(&owner).ok_or_else(invalid)?;
        if self.is_dummy() || physical.target.is_some() {
            return Err(invalid());
        }
        let parent_path = base.join(&owner);
        if path == parent_path {
            return Err(Error::new(
                "EINVALIDLOCATION",
                "setting fsParent to same path",
            ));
        }
        let key = path.strip_prefix(base).map_err(|_| invalid())?;
        let location = key.to_str().ok_or_else(invalid)?.replace('\\', "/");
        check_base(&location)?;
        if !path.starts_with(parent_path) || tree.inventory.get(&location).is_some() {
            return Err(invalid());
        }
        let legacy = self.node().legacy_peer_deps || tree.legacy_peer_deps;
        let mut next = Node::for_install(&location, self.node().package.clone(), legacy)?;
        next.manifest_name = self.node().manifest_name;
        next.manifest_name.restore(&mut next.package);
        next.errors.clone_from(&self.node().errors);
        tree.inventory.add(next);
        if tree
            .resolve_parent_of(&location)
            .is_none_or(|parent| parent.location != owner)
        {
            tree.inventory.delete(&location);
            return Err(invalid());
        }
        if let Err(error) = tree.reload_edges() {
            tree.inventory.delete(&location);
            tree.reload_edges()?;
            return Err(error);
        }
        Ok(location)
    }
}

impl Tree {
    pub fn resolve_parent_of(&self, location: &str) -> Option<&Node> {
        self.parent_of(location)
            .or_else(|| self.fs_parent_of(location))
    }

    /// Model assigning null to the parent of an installed link. Preserve
    /// the original target in the source graph until it is explicitly moved.
    pub fn detach_link_root(&mut self, location: &str) -> Result<LinkRootSplit<'_>, Error> {
        check_base(location)?;
        let invalid = || Error::new("EINVALIDLOCATION", location);
        let link = self.link(location).ok_or_else(invalid)?;
        let realpath = link.target().location.clone();
        check_base(&realpath)?;
        if self.is_workspace(link.node())
            || self.is_project_root(link.target())
            || self.is_workspace(link.target())
            || self.parent_of(location).is_none()
        {
            return Err(invalid());
        }
        let mut pending = Inventory::default();
        pending.add(Node::new("", serde_json::json!({"name":link.node().name}))?);
        let mut outside = self.inventory.empty_sibling();
        for (path, node) in self.inventory.iter() {
            if path == location {
                continue;
            }
            if suffix(path, location).is_some() || node.target.as_deref() == Some(location) {
                return Err(invalid());
            }
            outside.add(node.clone());
        }
        let mut remaining = Tree::from_inventory(outside, self.legacy_peer_deps);
        remaining.reload_edges()?;
        Ok(LinkRootSplit {
            owner: self,
            remaining,
            pending,
            realpath,
        })
    }

    /// Take a node and its physical descendants out of this inventory.
    /// Incoming links are suspended with their targets. An outgoing link
    /// cannot silently start referring to a different project after rebasing.
    pub fn detach_subtree(&mut self, location: &str) -> Result<SubtreeSplit<'_>, Error> {
        check_base(location)?;
        let root = self
            .inventory
            .get(location)
            .ok_or_else(|| Error::new("ENOENT", location))?;
        if root.target.is_some() || root.package.get("workspaces").is_some() {
            return Err(Error::new("EINVALIDLOCATION", location));
        }
        let mut outside = self.inventory.empty_sibling();
        let mut branch = Inventory::default();
        for (path, node) in self.inventory.iter() {
            let relative = suffix(path, location);
            let target = node.target.as_deref().and_then(|p| suffix(p, location));
            if relative.is_none() && target.is_none() {
                outside.add(node.clone());
                continue;
            }
            if self.is_workspace(node) || self.is_project_root(node) {
                return Err(Error::new("EINVALIDLOCATION", path));
            }
            let Some(relative) = relative else {
                continue;
            };
            if !relative.is_empty() {
                check_base(relative)?;
            }
            if node.target.is_some() && target.is_none() {
                return Err(Error::new("EINVALIDLOCATION", path));
            }
            let mut next = node.clone();
            next.location = relative.to_owned();
            next.target = target.map(str::to_owned);
            next.set_directories(None);
            next.registry_names.clear();
            next.edges_out.clear();
            if next.target.is_none() {
                next.load_deps()?;
            }
            branch.add(next);
        }
        let mut remaining = Tree::from_inventory(outside, self.legacy_peer_deps);
        let mut detached = Tree::from_inventory(branch, self.legacy_peer_deps);
        remaining.reload_edges()?;
        detached.reload_edges()?;
        Ok(SubtreeSplit {
            owner: self,
            remaining,
            detached,
        })
    }

    /// Install an existing physical target over a path in this in-memory
    /// graph. The returned inventory contains every displaced entry at its
    /// former location, including incoming links. Never write to the target.
    pub fn replace_branch_with_link(
        &mut self,
        location: &str,
        target: &str,
    ) -> Result<Inventory, Error> {
        check_base(location)?;
        let invalid = || Error::new("EINVALIDLOCATION", location);
        let provider = self.inventory.get(target).ok_or_else(invalid)?;
        if provider.target.is_some()
            || suffix(target, location).is_some()
            || self.is_workspace(provider)
        {
            return Err(invalid());
        }
        let link = Node::with_target_mode(
            location,
            provider.package.clone(),
            Some(target.to_owned()),
            provider.legacy_peer_deps || self.legacy_peer_deps,
        )?;
        let mut next = self.inventory.empty_sibling();
        let mut removed = Inventory::default();
        for (path, node) in self.inventory.iter() {
            if node.target.is_some() && suffix(location, path).is_some() && location != path {
                return Err(invalid());
            }
            if suffix(path, location).is_some()
                || node
                    .target
                    .as_deref()
                    .is_some_and(|p| suffix(p, location).is_some())
            {
                if self.is_project_root(node) || self.is_workspace(node) {
                    return Err(invalid());
                }
                removed.add(node.clone());
            } else {
                next.add(node.clone());
            }
        }
        next.add(link);
        let mut preview = Tree::from_inventory(next, self.legacy_peer_deps);
        preview.reload_edges()?;
        self.inventory = preview.inventory;
        Ok(removed)
    }
}

//! Attached Arborist links borrow their live target from the tree.
use crate::{Error, Node, Tree};
use serde_json::{json, Value};
use std::path::Path;

#[derive(Clone, Copy, Debug)]
pub struct Link<'a> {
    node: &'a Node,
    target: &'a Node,
    snapshot: bool,
}

impl<'a> Link<'a> {
    pub fn node(&self) -> &'a Node {
        self.node
    }

    pub fn target(&self) -> &'a Node {
        self.target
    }

    pub fn package(&self) -> &'a serde_json::Value {
        // Link.target captures the package object upon assignment. Replacing
        // the target manifest (including during #resolveLinks) leaves that
        // object in place. Only Link.version follows the replacement.
        if self.snapshot || self.node.package != self.target.package {
            &self.node.package
        } else {
            &self.target.package
        }
    }

    pub fn version(&self) -> &'a str {
        self.target.version()
    }

    pub fn resolved(&self) -> Option<String> {
        resolved_link(
            Some(Path::new(&self.node.location)),
            Path::new(&self.target.location),
        )
    }
}

fn resolved_link(path: Option<&Path>, target: &Path) -> Option<String> {
    let relative = crate::relpath::relpath(path?.parent()?, target);
    Some(format!("file:{relative}"))
}

impl Tree {
    pub fn link(&self, location: &str) -> Option<Link<'_>> {
        let node = self.inventory.get(location)?;
        let target = self.inventory.get(node.target.as_deref()?)?;
        target.target.is_none().then_some(Link {
            node,
            target,
            snapshot: self.inventory.virtual_inspection,
        })
    }

    pub fn links_in(&self, location: &str) -> Vec<Link<'_>> {
        let Some(target) = self.inventory.get(location).filter(|n| n.target.is_none()) else {
            return Vec::new();
        };
        self.inventory
            .query("realpath", Some(location))
            .filter(|node| node.target.as_deref() == Some(location))
            .map(|node| Link {
                node,
                target,
                snapshot: self.inventory.virtual_inspection,
            })
            .collect()
    }
}

/// A pathless link owns its temporary target until the pair is attached.
/// No placeholder or stale reverse index is published in the inventory.
#[derive(Debug)]
pub struct PendingLink {
    name: String,
    realpath: String,
    target: Option<Node>,
    fallback: Value,
    errors: Vec<Error>,
    legacy_peer_deps: Option<bool>,
}

#[derive(Clone, Copy, Debug)]
pub enum LinkParent<'a> {
    /// Explicit path in this tree, relative to the project root.
    Root(&'a str),
    /// Ordinary directory entry, outside a node_modules folder.
    FsParent(&'a str),
    /// Installed package under the given parent's node_modules.
    Parent(&'a str),
}

fn check_path(path: &str) -> Result<(), Error> {
    if path.split('/').any(|part| {
        matches!(part, "" | "." | "..")
            || part.contains(['\\', ':', '\0'])
            || part.ends_with([' ', '.'])
    }) {
        return Err(Error::new("EINVALIDLOCATION", path));
    }
    Ok(())
}

impl PendingLink {
    pub fn new(name: &str, realpath: &str, package: Value) -> Result<Self, Error> {
        if realpath.is_empty() {
            let message = "must provide realpath for Link node";
            return Err(Error::new("EMISSINGTARGET", message));
        }
        check_path(realpath)?;
        check_path(name)?;
        if !modpkg_validate_npm_package_name::validate(name).valid_for_old_packages {
            return Err(Error::new("EINVALIDPACKAGENAME", name));
        }
        // Link constructs its temporary target with the supplied name.
        // A realpath is not a declaration of the package's name.
        let declared = crate::node::ManifestName::read(&package);
        let mut target = Node::new(realpath, package)?;
        target.name = name.to_owned();
        target.manifest_name = declared;
        target.manifest_name.restore(&mut target.package);
        Ok(Self {
            name: name.into(),
            realpath: realpath.into(),
            target: Some(target),
            fallback: json!({}),
            errors: Vec::new(),
            legacy_peer_deps: None,
        })
    }

    /// Resolve the provisional target relative to its proposed install path.
    /// A pathless link cannot yet supply a relative file spec.
    pub fn resolved_at(&self, path: Option<&Path>) -> Option<String> {
        resolved_link(path, Path::new(&self.realpath))
    }

    pub fn realpath(&self) -> &str {
        &self.realpath
    }

    pub fn target(&self) -> Option<&Node> {
        self.target.as_ref()
    }

    pub fn package(&self) -> &Value {
        self.target().map_or(&self.fallback, |node| &node.package)
    }

    pub fn version(&self) -> &str {
        self.package()["version"].as_str().unwrap_or_default()
    }

    pub fn set_package(&mut self, package: Value) -> Result<(), Error> {
        if self.target.is_some() || !package.is_object() {
            return Err(Error::new("EINVALIDPACKAGEDATA", &self.name));
        }
        self.fallback = package;
        Ok(())
    }

    /// A target without a location inherits the provisional realpath.
    /// Rebuild its edges with the new origin before exposing it to callers.
    pub fn set_target(&mut self, target: Option<Node>) -> Result<(), Error> {
        if let Some(node) = target {
            if node.target.is_some() {
                return Err(Error::new("EINVALIDLOCATION", node.location));
            }
            let path = if node.location.is_empty() {
                &self.realpath
            } else {
                &node.location
            };
            check_path(path)?;
            let restore_name = node.package["name"].is_null();
            let mut target = Node::for_install(path, node.package, node.legacy_peer_deps)?;
            if !node.name.is_empty() {
                target.name = node.name;
            }
            target.errors = node.errors;
            target.manifest_name = node.manifest_name;
            target.manifest_resolution = node.manifest_resolution;
            if restore_name {
                target.manifest_name.restore(&mut target.package);
            }
            self.realpath.clone_from(&target.location);
            self.target = Some(target);
        } else if let Some(previous) = self.target.take() {
            // A temporary link has no indexed path. npm drops its target
            // but leaves the last package available to the version getter.
            // Detaching an installed link clears the package in set_link_target.
            self.fallback = previous.package;
        }
        Ok(())
    }

    pub fn attach(self, tree: &mut Tree, parent: LinkParent<'_>) -> Result<(), Error> {
        tree.link_destination("")?;
        let location = match parent {
            LinkParent::Root(path) => path.to_owned(),
            LinkParent::Parent(base) | LinkParent::FsParent(base) => {
                tree.link_destination(base)?;
                let prefix = if base.is_empty() {
                    String::new()
                } else {
                    format!("{base}/")
                };
                if matches!(parent, LinkParent::Parent(_)) {
                    format!("{prefix}node_modules/{}", self.name)
                } else {
                    format!("{prefix}{}", self.name)
                }
            }
        };
        check_path(&location)?;
        let target = self
            .target
            .ok_or_else(|| Error::new("EMISSINGTARGET", &location))?;
        if location == target.location
            || target.location.starts_with(&format!("{location}/"))
            || tree.inventory.get(&location).is_some()
        {
            return Err(Error::new("EEXIST", location));
        }
        let existing = tree.inventory.get(&target.location);
        let conflict = |n: &Node| n.target.is_some() || n.package != target.package;
        if existing.is_some_and(conflict) {
            return Err(Error::new("EEXIST", &target.location));
        }
        let prefix = format!("{location}/");
        let occupied = tree.inventory.iter().any(|(p, _)| p.starts_with(&prefix));
        if occupied {
            return Err(Error::new("EEXIST", location));
        }
        for path in [&location, &target.location] {
            let mut ancestor = path.as_str();
            while let Some((prefix, _)) = ancestor.rsplit_once('/') {
                let node = tree.inventory.get(prefix);
                if node.is_some_and(|n| n.target.is_some()) {
                    return Err(Error::new("EINVALIDLOCATION", path));
                }
                ancestor = prefix;
            }
        }
        // Prefer provenance from the live target when the pending
        // snapshot has the same package but came from another reader.
        let mut link = link_node(&location, existing.unwrap_or(&target))?;
        // Detaching cleared the package, but the logical link survives.
        link.errors = self.errors;
        if let Some(legacy) = self.legacy_peer_deps {
            link.legacy_peer_deps = legacy;
        }
        let inserted = existing.is_none();
        if inserted {
            tree.inventory.add(target);
        }
        if let Err(err) = tree.replace_link(&location, Some(link)) {
            if inserted {
                tree.inventory.delete(&self.realpath);
            }
            tree.reload_edges()?;
            return Err(err);
        }
        Ok(())
    }
}

pub(crate) fn link_node(location: &str, target: &Node) -> Result<Node, Error> {
    // Link._loadDeps is a no-op. The target already validated its own
    // declarations, and the alias may have a different package parent.
    target.link_snapshot(location)
}

impl Tree {
    /// A link constructed without a parent inherits the live target's root
    /// before it enters the inventory. Its own location does not choose it.
    pub fn link_from_target(&self, location: &str, target: &Node) -> Result<(Node, &Node), Error> {
        check_path(location)?;
        let root = self.owning_root(target)?;
        if target.target.is_some()
            || target.location == location
            || target.location.starts_with(&format!("{location}/"))
        {
            return Err(Error::new("EINVALIDLOCATION", location));
        }
        Ok((link_node(location, target)?, root))
    }

    fn link_destination(&self, path: &str) -> Result<&Node, Error> {
        self.inventory
            .get(path)
            .filter(|node| node.target.is_none())
            .ok_or_else(|| Error::new("EMISSINGTARGET", path))
    }

    /// Reindex all package fields and realpath, then update both sides of
    /// dependency edges, including override propagation through the new link.
    fn replace_link(&mut self, location: &str, link: Option<Node>) -> Result<(), Error> {
        let previous = self.inventory.delete(location);
        if let Some(link) = link {
            self.inventory.add(link);
        }
        if let Err(err) = self.reload_edges() {
            self.inventory.delete(location);
            if let Some(old) = previous {
                self.inventory.add(old);
                self.reload_edges()?;
            }
            return Err(err);
        }
        Ok(())
    }

    /// Retarget an attached link to another physical node in this tree.
    /// Detaching returns a pathless handle and leaves the target installed.
    pub fn set_link_target(
        &mut self,
        location: &str,
        target: Option<&str>,
    ) -> Result<Option<PendingLink>, Error> {
        let Some(current) = self.inventory.get(location) else {
            if target.is_none() {
                return Ok(None);
            }
            return Err(Error::new("ENOENT", location));
        };
        let Some(old) = current.target.as_deref() else {
            return Err(Error::new(
                "EINVALIDLOCATION",
                format!("cannot set target on non-Link Nodes: {location}"),
            ));
        };
        if let Some(path) = target {
            if !path.is_empty() {
                check_path(path)?;
            }
            if path.starts_with(&format!("{location}/")) {
                return Err(Error::new("EINVALIDLOCATION", path));
            }
            if path != old {
                let mut link = link_node(location, self.link_destination(path)?)?;
                // Link.target replaces the package and realpath, not the
                // link's own diagnostics or construction options.
                link.errors.clone_from(&current.errors);
                link.legacy_peer_deps = current.legacy_peer_deps;
                self.replace_link(location, Some(link))?;
            }
            Ok(None)
        } else {
            let detached = PendingLink {
                name: current.name.clone(),
                realpath: old.into(),
                target: None,
                fallback: json!({}),
                errors: current.errors.clone(),
                legacy_peer_deps: Some(current.legacy_peer_deps),
            };
            self.replace_link(location, None)?;
            Ok(Some(detached))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Arborist, Shrinkwrap};

    fn tree(packages: serde_json::Value) -> Tree {
        let data = json!({"lockfileVersion":3,"packages":packages});
        let lock = Shrinkwrap::from_json(data).unwrap();
        Arborist::load_from_shrinkwrap(lock, None).unwrap()
    }

    // npm/cli 7acc3775 test/link.js "link.target setter" and "temporary
    // link node pending attachment to a tree". The target and the logical
    // slot retain their own errors through both operations.
    #[test]
    fn link_retargeting_keeps_errors_with_their_original_nodes() {
        let slot = "node_modules/old";
        let mut graph = tree(json!({
            "":{"name":"root"},
            "one":{"name":"old","version":"1.0.0"},
            (slot):{"link":true,"resolved":"one"}
        }));
        let link = &mut graph.inventory.nodes[slot];
        link.errors.push(Error::new("EINVALID", "slot"));
        let mut target = Node::new("two", json!({"name":"new","version":"2.0.0"})).unwrap();
        target.errors.push(Error::new("ENOENT", "target"));
        let mut pending = PendingLink::new("alias", "two", json!({})).unwrap();
        pending.set_target(Some(target)).unwrap();
        pending.attach(&mut graph, LinkParent::Parent("")).unwrap();
        graph.set_link_target(slot, Some("two")).unwrap();
        let moved = graph.link(slot).unwrap();
        assert_eq!(moved.node().errors[0].message, "slot");
        assert_eq!(moved.target().errors[0].message, "target");
        let alias = graph.link("node_modules/alias").unwrap();
        assert!(alias.node().errors.is_empty());
        assert_eq!(alias.target().errors[0].message, "target");
        graph.set_link_target(slot, Some("one")).unwrap();
        let restored = graph.link(slot).unwrap();
        assert_eq!(restored.node().errors[0].message, "slot");
        assert!(restored.target().errors.is_empty());

        // An installed link whose target is cleared can be attached
        // again without attributing its errors to the new target.
        let mut pending = graph.set_link_target(slot, None).unwrap().unwrap();
        assert_eq!(pending.package(), &json!({}));
        let replacement = graph.inventory.get("two").unwrap().clone();
        pending.set_target(Some(replacement)).unwrap();
        pending.attach(&mut graph, LinkParent::Parent("")).unwrap();
        let attached = graph.link(slot).unwrap();
        assert_eq!(attached.node().errors[0].message, "slot");
        assert_eq!(attached.target().errors[0].message, "target");
    }

    // npm/cli 7acc3775 test/link.js "link.target setter": assigning a
    // target uses its current package object, including edits made after
    // the target's own constructor normalized its original manifest.
    #[test]
    fn retargeting_captures_the_assigned_package_without_normalizing_it_again() {
        let slot = "node_modules/leaf";
        let mut graph = tree(json!({
            "":{"name":"root"},
            "one":{"name":"leaf","version":"1.0.0"},
            "two":{"name":"leaf","version":"2.0.0"},
            (slot):{"link":true,"resolved":"one"}
        }));
        let package = &mut graph.inventory.nodes["two"].package;
        package["funding"] = json!("https://example.test/fund");
        package["scripts"] = json!({"test":false});
        graph.set_link_target(slot, Some("two")).unwrap();
        let link = graph.link(slot).unwrap();
        assert_eq!(link.package(), &link.target().package);
        assert_eq!(link.node().package["scripts"]["test"], false);
        assert_eq!(link.node().package["funding"], "https://example.test/fund");
    }

    // npm/cli 7acc3775 lib/link.js target setter and Link._loadDeps.
    // A link follows a legacy target without revalidating disabled peers.
    #[test]
    fn legacy_target_survives_pending_and_installed_link_changes() {
        let mut graph = tree(json!({
            "":{"name":"root"},
            "one":{"name":"leaf","version":"1.0.0"},
            "node_modules/leaf":{"link":true,"resolved":"one"}
        }));
        let package = json!({
            "name":"leaf","version":"2.0.0",
            "peerDependencies":{"bad":31},"dependencies":{"other":"1"}
        });
        let target = Node::for_install("two", package.clone(), true).unwrap();
        let mut pending = PendingLink::new("alias", "two", json!({})).unwrap();
        pending.set_target(Some(target)).unwrap();
        pending.attach(&mut graph, LinkParent::Parent("")).unwrap();
        let slot = "node_modules/leaf";
        graph.set_link_target(slot, Some("two")).unwrap();
        for path in [slot, "node_modules/alias"] {
            let link = graph.link(path).unwrap();
            assert_eq!(link.package(), &package);
            assert_eq!(link.version(), "2.0.0");
            assert!(link.node().edges_out.is_empty());
            assert!(link.target().edges_out.contains_key("other"));
            assert!(!link.target().edges_out.contains_key("bad"));
        }
        assert!(graph.links_in("one").is_empty());
        assert_eq!(graph.links_in("two").len(), 2);
    }

    // npm/cli@7acc3775 lib/link.js [_loadDeps], test/link.js "get root
    // from various places". A top-level alias cannot enable dev requests
    // which were disabled on its physical dependency.
    #[test]
    fn alias_of_installed_target_does_not_validate_disabled_dev_specs() {
        let mut graph = tree(json!({"":{"name":"root"}}));
        let package = json!({
            "name":"leaf","devDependencies":{"skip":21},"dependencies":{"keep":"1"}
        });
        let location = "node_modules/leaf";
        let child = Node::new(location, package.clone()).unwrap();
        graph.inventory.add(child);
        graph.reload_edges().unwrap();
        let target = graph.inventory.get(location).unwrap();
        let (link, root) = graph.link_from_target("aliases/slot", target).unwrap();
        assert!(std::ptr::eq(root, graph.root().unwrap()));
        assert_eq!(link.target.as_deref(), Some(location));
        assert_eq!(link.package, package);
        assert!(link.edges_out.is_empty());
        assert_eq!(target.edges_out.len(), 1);
        assert!(target.edges_out.contains_key("keep"));
    }

    #[test]
    fn link_to_root() {
        let tree = tree(json!({
            "": {"name":"root","dependencies":{"root":"file:."}},
            "node_modules/root": {"link":true,"resolved":""}
        }));
        let link = tree.link("node_modules/root").unwrap();
        let root = tree.root().unwrap();
        assert!(std::ptr::eq(link.target(), root));
        assert!(std::ptr::eq(link.package(), &root.package));
        assert!(link.node().edges_out.is_empty());
        assert_eq!(link.version(), "");
        assert_eq!(link.resolved().as_deref(), Some("file:.."));
        assert!(tree.link("").is_none());
        assert_eq!(tree.links_in("").len(), 1);
    }

    #[test]
    fn target_identity_tracks_the_inventory() {
        let dest = "x/z/y/a/b/c";
        let mut tree = tree(json!({
            "": {"name":"root"},
            "x/z/y/a/b/c": {"name":"foo","version":"1.2.3"},
            "x/y/z": {"link":true,"resolved":dest},
            "x/z/y/a/b/d": {"link":true,"resolved":dest}
        }));
        let first = tree.link("x/y/z").unwrap();
        let second = tree.link("x/z/y/a/b/d").unwrap();
        assert_eq!(first.resolved().as_deref(), Some("file:../z/y/a/b/c"));
        assert_eq!(second.resolved().as_deref(), Some("file:c"));
        assert_eq!(tree.links_in(dest).len(), 2);
        tree.inventory.delete(dest).unwrap();
        assert!(tree.link("x/y/z").is_none());
        assert!(tree.links_in(dest).is_empty());
        let new = Node::new(dest, json!({"name":"bar","version":"2.3.4"})).unwrap();
        tree.inventory.add(new);
        assert_eq!(tree.link("x/y/z").unwrap().version(), "2.3.4");
        assert_eq!(tree.links_in(dest).len(), 2);
        tree.inventory.delete("x/y/z").unwrap();
        assert_eq!(tree.links_in(dest).len(), 1);
    }

    fn check_forwarding(key: &str, replacement: &str, dep: &str, raw: &str, expected: &str) {
        let mut graph = tree(json!({
            "": {"name":"root","dependencies":{"foo":"1.0.0"},"overrides":{(key):replacement}},
            "node_modules/foo": {"link":true,"resolved":"store/foo"},
            "store/foo": {"name":"foo","version":"1.0.0","dependencies":{(dep):raw}}
        }));
        let check = |graph: &Tree| {
            let root = graph.root().unwrap();
            assert!(root.override_context.is_some());
            assert!(graph.edge_valid(&root.edges_out["foo"]));
            let link = graph.link("node_modules/foo").unwrap();
            assert!(link.node().override_context.is_some());
            assert_eq!(link.target().override_context.is_some(), expected != raw);
            let edge = &link.target().edges_out[dep];
            assert_eq!(edge.override_key.is_some(), expected != raw);
            assert_eq!(edge.raw_spec, raw);
            assert_eq!(edge.spec, expected);
        };
        check(&graph);
        graph.reload_edges().unwrap();
        check(&graph);
        if expected != raw {
            let mut detached = graph.inventory.get("node_modules/foo").unwrap().clone();
            detached.target = None;
            graph.inventory.add(detached);
            graph.reload_edges().unwrap();
            let target = graph.inventory.get("store/foo").unwrap();
            assert!(target.override_context.is_none());
            assert_eq!(target.edges_out[dep].spec, raw);
            assert!(target.edges_out[dep].override_key.is_none());
        }
    }

    #[test]
    fn transitive_match_through_cycle() {
        let graph = tree(json!({
            "": {"name":"root","dependencies":{"foo":"1"},"overrides":{"leaf":"2.0.0"}},
            "node_modules/foo": {"link":true,"resolved":"store/foo"},
            "store/foo": {"name":"foo","version":"1.0.0","dependencies":{"bar":"1"}},
            "node_modules/bar": {
                "version":"1.0.0","dependencies":{"foo":"1","leaf":"1.0.0"}
            }
        }));
        let bar = graph.inventory.get("node_modules/bar").unwrap();
        assert_eq!(bar.edges_out["leaf"].spec, "2.0.0");
        assert_eq!(bar.edges_out["foo"].to.as_deref(), Some("node_modules/foo"));
    }

    #[test]
    fn forwards_overrides_to_target() {
        check_forwarding("bar", "2.0.0", "bar", "1.0.0", "2.0.0");
    }

    #[test]
    fn unrelated_override_does_not_reach_link_target() {
        check_forwarding("bar", "2.0.0", "baz", "1.0.0", "1.0.0");
    }

    #[test]
    fn disjoint_override_does_not_reach_link_target() {
        check_forwarding("leaf@^3", "3.0.0", "leaf", "^1.0.0", "^1.0.0");
    }
}

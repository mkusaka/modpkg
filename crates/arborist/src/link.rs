//! Attached Arborist links borrow their live target from the tree.
use crate::{Node, Tree};
use std::path::Path;

#[derive(Clone, Copy, Debug)]
pub struct Link<'a> {
    node: &'a Node,
    target: &'a Node,
}

impl<'a> Link<'a> {
    pub fn node(&self) -> &'a Node {
        self.node
    }

    pub fn target(&self) -> &'a Node {
        self.target
    }

    pub fn package(&self) -> &'a serde_json::Value {
        &self.target.package
    }

    pub fn version(&self) -> &'a str {
        self.target.version()
    }

    pub fn resolved(&self) -> Option<String> {
        let base = Path::new(&self.node.location).parent()?;
        let rel = modpkg_npm_package_arg::relative(base, Path::new(&self.target.location));
        Some(format!("file:{}", rel.to_string_lossy().replace('\\', "/")))
    }
}

impl Tree {
    pub fn link(&self, location: &str) -> Option<Link<'_>> {
        let node = self.inventory.get(location)?;
        let target = self.inventory.get(node.target.as_deref()?)?;
        target.target.is_none().then_some(Link { node, target })
    }

    pub fn links_in(&self, location: &str) -> Vec<Link<'_>> {
        let Some(target) = self.inventory.get(location).filter(|n| n.target.is_none()) else {
            return Vec::new();
        };
        self.inventory
            .query("realpath", Some(location))
            .filter(|node| node.target.as_deref() == Some(location))
            .map(|node| Link { node, target })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Arborist, Shrinkwrap};
    use serde_json::json;

    fn tree(packages: serde_json::Value) -> Tree {
        let data = json!({"lockfileVersion":3,"packages":packages});
        let lock = Shrinkwrap::from_json(data).unwrap();
        Arborist::load_from_shrinkwrap(lock, None).unwrap()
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

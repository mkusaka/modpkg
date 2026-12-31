//! Node relationships. Cross-node lookups go through the owning
//! inventory so an edited graph cannot retain stale pointers.
use crate::{Edge, Node, Tree};
use std::borrow::Cow;
use std::path::{Path, PathBuf};

impl Node {
    pub fn version(&self) -> &str {
        // lib/link.js follows the target. Inspection caches that value
        // separately so a link can keep its original package and pkgid.
        if self.target.is_some() {
            return self.version.as_deref().unwrap_or_default();
        }
        self.package["version"].as_str().unwrap_or_default()
    }

    /// Arborist's logical identity comparison. This is deliberately separate
    /// from the digest and source checks required before reusing an archive.
    pub fn matches(&self, other: &Self) -> bool {
        if std::ptr::eq(self, other) {
            return true;
        }
        if self.name != other.name {
            return false;
        }
        if self.target.is_some() || other.target.is_some() {
            return self.target == other.target;
        }
        if self.is_top() && other.is_top() {
            return self.location == other.location;
        }
        self.matches_package(other)
    }

    // npm asks candidate.matches(current). Only a link on the left
    // requires another link. A link on the right has its own relative
    // resolution and no integrity, regardless of its target metadata.
    pub(crate) fn matches_installed(&self, current: &Self, installed: &Tree) -> bool {
        if self.target.is_some() || current.target.is_none() {
            return self.matches(current);
        }
        if self.name != current.name {
            return false;
        }
        let Some(link) = installed.link(&current.location) else {
            return false;
        };
        if let Some(source) = self.identity_resolution() {
            return link.resolved().as_deref() == Some(source.as_ref());
        }
        // Node.matches compares a link's own packageName with the
        // version forwarded by Link.version. This also applies to links
        // already attached when a target's package object is replaced.
        self.matches_release(current, link.target())
    }

    fn same_project_path(&self, tree: &Tree, other: &Self, other_tree: &Tree) -> bool {
        let path = |tree: &Tree, node: &Node| {
            let base = tree.inventory.known_root_path()?;
            modpkg_npm_package_arg::node_resolve(&base.join(&node.location)).ok()
        };
        match (path(tree, self), path(other_tree, other)) {
            (Some(left), Some(right)) => left == right,
            _ => self.location == other.location,
        }
    }

    // Links in different inventories may share a location without sharing
    // a package. Resolve each side before applying npm's identity priority.
    pub(crate) fn matches_in(&self, tree: &Tree, other: &Self, other_tree: &Tree) -> bool {
        if self.name != other.name {
            return false;
        }
        match (&self.target, &other.target) {
            (None, None) => self.matches_physical(tree, other, other_tree),
            (Some(left), Some(right)) => {
                let Some(a) = tree.inventory.get(left) else {
                    return false;
                };
                let Some(b) = other_tree.inventory.get(right) else {
                    return false;
                };
                a.target.is_none()
                    && b.target.is_none()
                    && a.name == b.name
                    && a.matches_physical(tree, b, other_tree)
            }
            _ => self.matches_installed(other, other_tree),
        }
    }

    fn matches_physical(&self, tree: &Tree, other: &Self, other_tree: &Tree) -> bool {
        if std::ptr::eq(self, other) {
            return true;
        }
        // A physical workspace is a top but not a project root.
        if tree.is_project_root(self) && other_tree.is_project_root(other) {
            return self.same_project_path(tree, other, other_tree);
        }
        // loadVirtual uses consistentResolve for each lock independently.
        // Integrity takes precedence over local paths and hosted Git forms.
        if tree.inventory.uses_virtual_metadata() && other_tree.inventory.uses_virtual_metadata() {
            if let Some(same) = self.matching_integrity(other) {
                return same;
            }
            let resolve = |node: &Node, tree: &Tree| {
                let base = tree.inventory.known_root_path()?;
                node.virtual_resolution(base)
            };
            if let (Some(a), Some(b)) = (resolve(self, tree), resolve(other, other_tree)) {
                return a == b;
            }
        }
        self.matches_package(other)
            || std::ptr::eq(tree, other_tree) && self.same_lock_resolution(other)
    }

    // loadVirtual assigns consistentResolve(sw.resolved) before matches.
    // Compare only within a common root. Keep distinct integrity pins
    // authoritative, and never rebase parent paths against the caller's cwd.
    fn same_lock_resolution(&self, other: &Self) -> bool {
        use modpkg_npm_package_arg::{npa, Kind};
        use std::path::Component;
        if self.matching_integrity(other).is_some() {
            return false;
        }
        let normalize = |node: &Self| {
            let source = node.package.get("resolved")?;
            let base = Path::new(".");
            let spec = npa(source.as_str()?, base).ok()?;
            match spec.kind {
                Kind::Git => {
                    crate::consistent_resolve::consistent_resolve(Some(source), base, None, false)
                }
                Kind::File | Kind::Directory => {
                    let raw = spec
                        .raw_spec
                        .strip_prefix("file:")
                        .unwrap_or(&spec.raw_spec);
                    let local = !raw.starts_with('~')
                        && !raw.contains('%')
                        && Path::new(raw)
                            .components()
                            .all(|p| matches!(p, Component::Normal(_) | Component::CurDir));
                    spec.fetch_spec.filter(|_| local)
                }
                _ => None,
            }
        };
        normalize(self).is_some_and(|a| normalize(other).is_some_and(|b| a == b))
    }

    pub(crate) fn identity_resolution(&self) -> Option<Cow<'_, str>> {
        if let Some(url) = self.package["resolved"].as_str().filter(|s| !s.is_empty()) {
            return Some(Cow::Borrowed(url));
        }
        // Old manifests may record an absolute path from another checkout.
        self.resolved_from(Path::new(".")).map(Cow::Owned)
    }

    fn matching_integrity(&self, other: &Self) -> Option<bool> {
        // Node.integrity uses the first truthy value. A non-string lock
        // field still blocks fallback to _integrity or a matching URL.
        fn pin(node: &Node) -> Option<&serde_json::Value> {
            ["integrity", "_integrity"]
                .into_iter()
                .find_map(|key| node.package.get(key).filter(|v| super::truthy(v)))
        }
        let (a, b) = (pin(self)?, pin(other)?);
        Some(super::same_node_value(Some(a), Some(b)))
    }

    fn matches_package(&self, other: &Self) -> bool {
        if let Some(same) = self.matching_integrity(other) {
            return same;
        }
        if let (Some(a), Some(b)) = (self.identity_resolution(), other.identity_resolution()) {
            return a == b;
        }
        self.matches_release(other, other)
    }

    // lib/node.js packageName returns null when the loaded package
    // declares no name. A slot can still have a usable installation name.
    pub(crate) fn identity_name(&self) -> Option<&str> {
        self.declared_name().filter(|name| !name.is_empty())
    }

    fn matches_release(&self, other: &Self, target: &Self) -> bool {
        // Unlike the fetch APIs, Node.matches compares the raw values
        // of both getters, and requires both of them to be truthy.
        let name = self.manifest_name_value();
        let version = self.package.get("version");
        name.is_some_and(super::truthy)
            && version.is_some_and(super::truthy)
            && super::same_node_value(name, other.manifest_name_value())
            && super::same_node_value(version, target.package.get("version"))
    }
}

impl Tree {
    // Link.version follows the target even before reload_edges updates
    // the snapshot. A detached placement candidate can occupy the same
    // logical slot as an installed link without sharing its target.
    pub(crate) fn attached_version<'a>(&'a self, node: &'a Node) -> &'a str {
        if node.target.is_none() {
            return node.version();
        }
        self.link(&node.location)
            .filter(|link| std::ptr::eq(link.node(), node))
            .map_or_else(|| node.version(), |link| link.version())
    }

    /// Inventory membership encodes Node.root, independently of the
    /// physical parent chain. Equal locations in other trees are unrelated.
    pub(crate) fn owning_root(&self, node: &Node) -> Result<&Node, crate::Error> {
        self.inventory
            .get(&node.location)
            .filter(|entry| std::ptr::eq(*entry, node))
            .and_then(|_| self.root())
            .ok_or_else(|| crate::Error::new("EINVALIDLOCATION", &node.location))
    }

    /// Normalize a same-tree root assignment through an attached node.
    /// Both references already point into one inventory, so there is no
    /// parent change or reindex. Moving a detached graph uses adopt_root.
    pub fn root_for_assignment(&self, node: &Node, via: &Node) -> Result<&Node, crate::Error> {
        self.owning_root(node)?;
        self.owning_root(via)
    }

    /// Walk the physical ancestors, including non-node_modules directories.
    pub fn ancestry(&self, location: &str) -> impl Iterator<Item = &Node> {
        std::iter::successors(self.inventory.get(location), |node| {
            let mut at = node.location.as_str();
            while !at.is_empty() {
                // Stripping a trailing ".." would walk *down* toward the
                // project. Find the closest known directory farther up.
                if (at == ".." || at.ends_with("/..")) && at.split('/').all(|p| p == "..") {
                    return self
                        .inventory
                        .iter()
                        .filter(|(path, _)| {
                            path.len() > at.len() && path.split('/').all(|p| p == "..")
                        })
                        .min_by_key(|(path, _)| path.len())
                        .map(|(_, parent)| parent);
                }
                at = at.rsplit_once('/').map_or("", |(prefix, _)| prefix);
                if let Some(parent) = self.inventory.get(at) {
                    return Some(parent);
                }
            }
            None
        })
    }

    /// Classify the incoming request types, including unsatisfied edges.
    /// Fetch authorization instead uses registry_package_names.
    pub fn is_registry_dependency(&self, node: &Node) -> bool {
        let mut found = false;
        for (_, edge) in self.live_incoming(node) {
            // Node.isRegistryDependency calls npa(edge.spec).
            // The spec can already include a registry name.
            if !modpkg_npm_package_arg::npa(&edge.spec, Path::new("."))
                .is_ok_and(|spec| spec.registry == Some(true))
            {
                return false;
            }
            found = true;
        }
        found
    }

    // A removed or replaced owner may still appear in the reverse
    // index until the next edge reload. npm follows live Edge objects.
    fn live_request(&self, node: &Node, key: &(String, String)) -> Option<(&Node, &Edge)> {
        let (from, name) = key;
        let source = self.inventory.get(from)?;
        let edge = source.edges_out.get(name)?;
        (edge.to.as_deref() == Some(node.location.as_str())).then_some((source, edge))
    }

    pub(crate) fn live_incoming<'a>(
        &'a self,
        node: &'a Node,
    ) -> impl Iterator<Item = (&'a Node, &'a Edge)> {
        node.edges_in
            .iter()
            .filter_map(move |key| self.live_request(node, key))
    }

    pub(super) fn workspace_edge_for(&self, node: &Node) -> Option<&crate::Edge> {
        if node.location.is_empty() {
            return None;
        }
        let target = node
            .target
            .as_deref()
            .and_then(|to| self.inventory.get(to))
            .unwrap_or(node);
        self.root()
            .and_then(|root| {
                // Node.isWorkspace uses this node's own packageName.
                // A virtual link can retain its name after the target
                // loses it. A folder fallback is not a declared name.
                let name = node.identity_name()?;
                root.edges_out.get(name).or_else(|| {
                    // npm's edgesOut is case insensitive. Look up alternate
                    // spellings via the target's links, not a root-wide scan.
                    use crate::case_insensitive_map::normalize;
                    let key = normalize(name);
                    self.inventory
                        .query("realpath", Some(&target.location))
                        .flat_map(|entry| &entry.edges_in)
                        .filter(|(from, _)| from.is_empty())
                        .find(|(_, request)| normalize(request) == key)
                        .and_then(|(_, request)| root.edges_out.get(request))
                })
            })
            .filter(|edge| edge.workspace())
    }

    pub fn is_workspace(&self, node: &Node) -> bool {
        self.workspace_edge_for(node)
            .and_then(|edge| edge.to.as_deref())
            .and_then(|loc| self.inventory.get(loc))
            .is_some_and(|link| {
                // Matching locations in another inventory are distinct nodes.
                !self.is_project_root(node)
                    && (std::ptr::eq(link, node)
                        || link
                            .target
                            .as_deref()
                            .and_then(|loc| self.inventory.get(loc))
                            .is_some_and(|target| std::ptr::eq(target, node)))
            })
    }

    /// Virtual links retain the bin declaration seen at construction.
    /// Install plans continue to expose the current target's commands.
    pub fn bin_paths(
        &self,
        node: &Node,
        project: &Path,
        global: bool,
    ) -> std::io::Result<Vec<PathBuf>> {
        let Some(parent) = self.parent_of(&node.location) else {
            return Ok(vec![]);
        };
        let source = if self.inventory.uses_virtual_metadata() {
            node
        } else {
            node.target
                .as_deref()
                .and_then(|t| self.inventory.get(t))
                .unwrap_or(node)
        };
        modpkg_bin_links::get_paths(
            &project.join(&node.location),
            &source.package,
            global && self.is_project_root(parent),
            global,
        )
    }
}

impl Tree {
    pub fn bundler(&self, location: &str) -> Option<&Node> {
        self.find_bundler(location, None)
    }

    /// Mirror Node.getBundler without recursion on deep dependency chains.
    /// Visit the physical parent first. A consumer can share its bundler only
    /// when that bundler is also the current node's direct parent.
    pub fn bundler_with_visited(&self, location: &str, visited: &mut Vec<String>) -> Option<&Node> {
        self.find_bundler(location, Some(visited))
    }

    fn find_bundler(&self, location: &str, mut log: Option<&mut Vec<String>>) -> Option<&Node> {
        enum Step<'a> {
            Enter(&'a Node),
            Parent(&'a Node, &'a Node),
            Consumer(&'a Node, &'a Node, usize),
        }
        // The tree stays borrowed for the whole walk. Keep the cycle
        // guard on inventory locations and allocate owned names only if
        // the caller supplied getBundler's optional traversal log.
        let mut seen = std::collections::HashSet::new();
        if let Some(paths) = &log {
            for path in paths.iter() {
                if let Some(node) = self.inventory.get(path) {
                    seen.insert(node.location.as_str());
                }
            }
        }
        let mut pending = vec![Step::Enter(self.inventory.get(location)?)];
        let mut owner: Option<&Node> = None;
        while let Some(step) = pending.pop() {
            match step {
                Step::Enter(node) => {
                    owner = None;
                    if !seen.insert(node.location.as_str()) {
                        continue;
                    }
                    if let Some(paths) = &mut log {
                        paths.push(node.location.clone());
                    }
                    if let Some(parent) = node.in_node_modules().and_then(|p| self.inventory.get(p))
                    {
                        pending.push(Step::Parent(node, parent));
                        pending.push(Step::Enter(parent));
                    }
                }
                Step::Parent(node, parent) => {
                    if owner.is_some() {
                        continue;
                    }
                    if parent.bundles(&node.name) {
                        owner = Some(parent);
                    } else {
                        pending.push(Step::Consumer(node, parent, 0));
                    }
                }
                Step::Consumer(node, parent, i) => {
                    if owner.is_some_and(|p| p.location == parent.location) {
                        continue;
                    }
                    owner = None;
                    if let Some(key) = node.edges_in.get(i) {
                        pending.push(Step::Consumer(node, parent, i + 1));
                        if let Some((consumer, _)) = self.live_request(node, key) {
                            pending.push(Step::Enter(consumer));
                        }
                    }
                }
            }
        }
        owner
    }
}

impl Node {
    /// Keep every requested spelling and insertion order, even when two
    /// workspace names resolve through one case-insensitive dependency edge.
    pub fn workspaces(&self, base: &Path) -> Option<modpkg_map_workspaces::Workspaces> {
        let members = self.workspace_map()?;
        Some(
            members
                .iter()
                .map(|(name, path)| (name.clone(), base.join(path)))
                .collect(),
        )
    }
}

impl Tree {
    /// Replace the resolved workspace map without changing manifest globs.
    pub fn set_workspaces(
        &mut self,
        members: modpkg_map_workspaces::Workspaces,
        base: &Path,
    ) -> Result<(), crate::Error> {
        for path in members.values() {
            if !path.strip_prefix(base).is_ok_and(|relative| {
                relative
                    .components()
                    .all(|p| matches!(p, std::path::Component::Normal(_)))
            }) {
                return Err(crate::Error::new(
                    "EINVALIDLOCATION",
                    path.display().to_string(),
                ));
            }
        }
        let mut next = self
            .root()
            .ok_or_else(|| crate::Error::new("EUSAGE", "Missing root"))?
            .clone();
        next.set_resolved_workspaces(members, base)?;
        self.inventory.nodes[""] = next;
        self.reload_edges()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Inventory;
    use serde_json::json;

    // npm/cli 7acc3775 test/node.js "detect that two nodes are the same thing"
    // and lib/node.js matches. JS uses strict equality after each fallback.
    #[test]
    fn matching_preserves_typed_identity_and_the_first_truthy_pin() {
        let node = |pkg| Node::new("node_modules/pkg", pkg).unwrap();
        for (left, right, expected) in [
            (json!(1), json!(1.0), true),
            (json!(1), json!("1"), false),
            (json!(true), json!(true), true),
            (json!(false), json!(false), false),
            (json!(["1"]), json!(["1"]), false),
        ] {
            for field in ["name", "version"] {
                let mut a = json!({"name":"pkg","version":"1.0.0"});
                let mut b = a.clone();
                a[field] = left.clone();
                b[field] = right.clone();
                assert_eq!(node(a).matches(&node(b)), expected, "{field}");
            }
        }
        let pin = |value| {
            let pkg = json!({"integrity":value,"_integrity":"old","resolved":"file:pkg.tgz"});
            node(pkg)
        };
        assert!(!pin(json!(1)).matches(&pin(json!("1"))));
        assert!(!pin(json!(["old"])).matches(&pin(json!(["old"]))));
        assert!(pin(json!(false)).matches(&pin(json!("old"))));
    }

    // npm/cli 7acc3775 test/node.js "same resolved means same thing,
    // if no integrity" and load-virtual.js #loadNode. Identical relative
    // file specs may resolve to different archives in separate projects.
    #[test]
    fn virtual_file_identity_uses_each_lock_directory_after_integrity() {
        let make = |base: &str, source: &str, integrity: &str| {
            let mut inventory = Inventory::with_root_path(base);
            inventory.virtual_inspection = true;
            inventory.add(Node::new("", json!({})).unwrap());
            let pkg = json!({"name":"x","resolved":source,"integrity":integrity});
            inventory.add(Node::new("node_modules/x", pkg).unwrap());
            Tree::from_inventory(inventory, false)
        };
        for (source, left, right, expected) in [
            ("file:x.tgz", "", "", false),
            ("file:x.tgz", "sha512-a", "", false),
            ("file:x.tgz", "sha512-a", "sha512-a", true),
            ("file:../a/x.tgz", "", "", true),
            ("../a/x.tgz", "", "", true),
            ("./x.tgz", "", "", false),
            ("file:../a/x.tgz", "sha512-a", "sha512-b", false),
        ] {
            let mut a = make("a", "file:x.tgz", left);
            let b = make("b", source, right);
            for supplied in [false, true] {
                // loadVirtual({root}) also loads each child via #loadNode.
                a.inventory.virtual_inspection = !supplied;
                a.inventory.hydrated_root = supplied;
                let x = a.inventory.get("node_modules/x").unwrap();
                let y = b.inventory.get("node_modules/x").unwrap();
                assert_eq!(x.matches_in(&a, y, &b), expected);
                assert_eq!(y.matches_in(&b, x, &a), expected);
            }
        }

        // test/consistent-resolve.js hosted forms also apply across locks.
        for (source, expected) in [
            ("git+ssh://git@github.com/a/b.git#main", true),
            ("git://github.com/a/b#main", true),
            ("git://github.com/a/b#other", false),
            ("git+https://github.com/a/b.git#main", false),
        ] {
            let a = make("a", "github:a/b#main", "");
            let b = make("b", source, "");
            let x = a.inventory.get("node_modules/x").unwrap();
            let y = b.inventory.get("node_modules/x").unwrap();
            assert_eq!(x.matches_in(&a, y, &b), expected);
            assert_eq!(y.matches_in(&b, x, &a), expected);
        }
    }

    // npm/cli 7acc3775 test/node.js "root nodes do not match if paths
    // differ". Equal package identity and empty locations are insufficient
    // for separate projects, even when compared through self-links.
    #[test]
    fn project_roots_compare_known_paths_across_inventories() {
        let make = |base: &str| {
            let mut inventory = Inventory::with_root_path(base);
            let pkg = json!({"name":"x","version":"1.2.3"});
            inventory.add(Node::new("", pkg.clone()).unwrap());
            let mut link = Node::new("node_modules/x", pkg).unwrap();
            link.target = Some(String::new());
            inventory.add(link);
            Tree::from_inventory(inventory, false)
        };
        let a = make("a/x");
        for (path, expected) in [("a/x", true), ("a/lib/../x", true), ("b/x", false)] {
            let b = make(path);
            for location in ["", "node_modules/x"] {
                let left = a.inventory.get(location).unwrap();
                let right = b.inventory.get(location).unwrap();
                assert_eq!(left.matches_in(&a, right, &b), expected);
                assert_eq!(right.matches_in(&b, left, &a), expected);
            }
        }
    }

    // npm/cli 7acc3775 test/node.js "detect that two nodes are the same
    // thing". The path shortcut in Node.matches is for project roots only.
    #[test]
    fn physical_tops_match_packages_across_inventories() {
        let make = |location: &str, version: &str| {
            let mut inventory = Inventory::default();
            let pkg = json!({"name":"foo","version":version});
            inventory.add(Node::new("", pkg.clone()).unwrap());
            inventory.add(Node::new(location, pkg).unwrap());
            Tree::from_inventory(inventory, false)
        };
        let before = make("pack/foo", "1.0.0");
        let a = before.inventory.get("pack/foo").unwrap();
        for path in ["pack/foo", "another/foo"] {
            for version in ["1.0.0", "2.0.0"] {
                let after = make(path, version);
                let b = after.inventory.get(path).unwrap();
                assert_eq!(a.matches_in(&before, b, &after), version == "1.0.0");
                assert_eq!(b.matches_in(&after, a, &before), version == "1.0.0");
                let root = before.root().unwrap();
                assert!(root.matches_in(&before, after.root().unwrap(), &after));
                assert_eq!(root.matches_in(&before, b, &after), version == "1.0.0");
            }
        }
    }

    // npm/cli@7acc3775 Node.binPaths reads the link's package even
    // after a package assignment changes the live Link.version.
    #[test]
    fn supplied_virtual_links_keep_their_bin_snapshot_after_target_edits() {
        use crate::{Arborist, Shrinkwrap};

        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path();
        let arb = Arborist::new(path);
        let root = json!({"name":"root","dependencies":{"cli":"file:lib"}});
        let data = json!({"lockfileVersion":3,"requires":true,"packages":{
            "":root,"lib":{"name":"cli","version":"1.0.0","bin":{"old":"run"}},
            "node_modules/cli":{"link":true,"resolved":"lib"}
        }});
        std::fs::write(path.join("package-lock.json"), data.to_string()).unwrap();
        for supplied in [false, true] {
            let initial = json!({"lockfileVersion":3,"packages":{"":root}});
            let source = Shrinkwrap::from_json(initial).unwrap();
            let mut tree = Arborist::load_from_shrinkwrap(source, None).unwrap();
            let lock = Shrinkwrap::from_json(data.clone()).unwrap();
            let metadata = supplied.then_some(lock);
            arb.load_virtual_into(&mut tree, metadata).unwrap();
            let slot = "node_modules/cli";
            let link = tree.inventory.get(slot).unwrap();
            let before = tree.bin_paths(link, path, false).unwrap();
            assert!(before.contains(&path.join("node_modules/.bin/old")));
            tree.inventory.nodes["lib"].package =
                json!({"name":"cli","version":"2.0.0","bin":{"fresh":"new"}});
            tree.reload_edges().unwrap();
            let link = tree.inventory.get(slot).unwrap();
            assert_eq!(link.version(), "2.0.0");
            assert_eq!(tree.bin_paths(link, path, false).unwrap(), before);
        }
    }

    // npm/cli 7acc3775 node.js matches and link.js version. On npm
    // 11.21.3 only the first alias retains the name from the lock.
    #[test]
    fn installed_links_mix_their_own_name_with_the_live_target_version() {
        use crate::{Arborist, Shrinkwrap};

        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path();
        let root = json!({"name":"root","dependencies":{"a":"file:lib","b":"file:lib"}});
        let live = json!({"name":"new-name","version":"2.0.0"});
        std::fs::create_dir(path.join("lib")).unwrap();
        std::fs::write(path.join("lib/package.json"), live.to_string()).unwrap();
        let lock = Shrinkwrap::from_json(json!({
            "lockfileVersion":3,"packages":{
                "":root,
                "lib":{"name":"lib","version":"1.0.0"},
                "node_modules/a":{"link":true,"resolved":"lib"},
                "node_modules/b":{"link":true,"resolved":"lib"}
            }
        }))
        .unwrap();
        let tree = Arborist::new(path)
            .load_inspection_tree(lock, Some(root))
            .unwrap();
        for (slot, expected) in [("node_modules/a", "lib"), ("node_modules/b", "new-name")] {
            let link = tree.inventory.get(slot).unwrap();
            for name in ["lib", "new-name"] {
                for version in ["1.0.0", "2.0.0"] {
                    let pkg = json!({"name":name,"version":version});
                    let candidate = Node::new(slot, pkg).unwrap();
                    assert_eq!(
                        candidate.matches_installed(link, &tree),
                        name == expected && version == "2.0.0"
                    );
                    assert!(!link.matches_installed(&candidate, &tree));
                }
            }
        }
    }

    // npm/cli 7acc3775 test/node.js "detect that two nodes are the same
    // thing". Replacing a target's manifest does not retarget older links.
    #[test]
    fn links_attached_before_and_after_a_target_rename_match_different_names() {
        use crate::link::{LinkParent, PendingLink};

        let mut inventory = Inventory::default();
        inventory.add(Node::new("", json!({"name":"root"})).unwrap());
        let mut tree = Tree::from_inventory(inventory, false);
        let initial = json!({"name":"lib","version":"1.0.0"});
        let live = json!({"name":"new-name","version":"2.0.0"});
        PendingLink::new("a", "lib", initial)
            .unwrap()
            .attach(&mut tree, LinkParent::Parent(""))
            .unwrap();
        tree.inventory.add(Node::new("lib", live.clone()).unwrap());
        PendingLink::new("b", "lib", live)
            .unwrap()
            .attach(&mut tree, LinkParent::Parent(""))
            .unwrap();
        for (slot, expected) in [("node_modules/a", "lib"), ("node_modules/b", "new-name")] {
            let link = tree.inventory.get(slot).unwrap();
            for name in ["lib", "new-name"] {
                let pkg = json!({"name":name,"version":"2.0.0"});
                let candidate = Node::new(slot, pkg).unwrap();
                assert_eq!(candidate.matches_installed(link, &tree), name == expected);
                assert!(!link.matches_installed(&candidate, &tree));
            }
        }
    }

    // npm/cli 7acc3775 workspaces/arborist/lib/node.js: isWorkspace
    // queries a CaseInsensitiveMap and still checks the resolved identity.
    #[test]
    fn workspace_name_variants_match_only_the_selected_link_and_target() {
        for name in ["Lib", "lib", "LIB", "ＬＩＢ", "other"] {
            let mut inventory = Inventory::default();
            inventory.add(Node::new("", json!({"name": "root"})).unwrap());
            inventory.add(Node::new("packages/lib", json!({"name": name})).unwrap());
            let mut tree = Tree::from_inventory(inventory, false);
            for path in ["node_modules/Lib", "node_modules/alias"] {
                let target = tree.inventory.get("packages/lib").unwrap();
                let (link, _) = tree.link_from_target(path, target).unwrap();
                tree.inventory.add(link);
            }
            let base = Path::new("repo");
            let mut members = modpkg_map_workspaces::Workspaces::default();
            members.insert("Lib".into(), base.join("packages/lib"));
            tree.set_workspaces(members, base).unwrap();
            for path in ["node_modules/Lib", "packages/lib", "node_modules/alias"] {
                let expected = name != "other" && path != "node_modules/alias";
                let node = tree.inventory.get(path).unwrap();
                assert_eq!(tree.is_workspace(node), expected, "{name}: {path}");
            }
        }
    }
}

//! Construction state for detached Arborist nodes. Paths and initial flags
//! live here only until the owning inventory supplies graph relationships.
use crate::{consistent_resolve::consistent_resolve, Error, Flags, Node, Tree};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

/// npm infers the installation name from the directory and optional scope.
pub fn folder_name(path: &Path) -> Option<String> {
    let name = path.file_name()?.to_str()?;
    let scope = path.parent()?.file_name().and_then(|s| s.to_str());
    match scope.filter(|s| s.starts_with('@')) {
        Some(scope) => Some(format!("{scope}/{name}")),
        None => Some(name.into()),
    }
}

/// Constructor state belongs to a node, never to its package manifest.
#[derive(Debug, Default)]
pub struct DetachedOptions {
    pub install_links: bool,
    pub is_in_store: bool,
    pub legacy_peer_deps: bool,
    pub npm_extension_applied: Option<Value>,
    pub package_extensions_applied: Option<Value>,
    pub patched: Option<Value>,
}

fn standalone(
    name: String,
    package: Value,
    options: &DetachedOptions,
    normalize: bool,
    load_dev: Option<bool>,
) -> Result<Node, Error> {
    let declared = super::ManifestName::read(&package);
    let mut node = if normalize {
        let mut package = super::inspected_package(package, false)?;
        super::inspect_id(&mut package, false)?;
        Node::without_edges("", package, None, options.legacy_peer_deps)?
    } else {
        Node::from_package_object("", package, None, options.legacy_peer_deps)
    };
    if let Some(dev) = load_dev {
        node.read_declarations(true, dev && !options.is_in_store, normalize)?;
    }
    node.name = name;
    node.manifest_name = declared;
    declared.restore(&mut node.package);
    Ok(node)
}

#[derive(Debug)]
struct LinkState {
    realpath: PathBuf,
    is_store_link: bool,
}

#[derive(Debug)]
pub struct DetachedNode {
    node: Node,
    path: Option<PathBuf>,
    link: Option<LinkState>,
    dummy: bool,
    options: DetachedOptions,
    source_reference: Option<String>,
    pub query_context: serde_json::Map<String, Value>,
}

impl DetachedNode {
    /// Constructor input may be absent or invalid in an exploratory graph.
    /// Node::new and all lockfile and actual-tree loaders stay strict.
    pub fn new(
        path: Option<&Path>,
        realpath: Option<&Path>,
        package: Value,
    ) -> Result<Self, Error> {
        Self::with_options(path, realpath, package, DetachedOptions::default())
    }

    pub fn with_options(
        path: Option<&Path>,
        realpath: Option<&Path>,
        package: Value,
        options: DetachedOptions,
    ) -> Result<Self, Error> {
        Self::construct(path, realpath, package, options, None, None)
    }

    fn construct(
        path: Option<&Path>,
        realpath: Option<&Path>,
        package: Value,
        options: DetachedOptions,
        source: Option<&str>,
        link: Option<LinkState>,
    ) -> Result<Self, Error> {
        let pkg = if package.is_object() {
            package
        } else {
            json!({})
        };
        let name = path
            .and_then(folder_name)
            .or_else(|| pkg["name"].as_str().map(str::to_owned))
            .or_else(|| realpath.and_then(folder_name))
            .unwrap_or_default();
        let system_root = path.is_some_and(|p| p.has_root() && p.parent().is_none());
        if name.is_empty() && !system_root {
            return Err(Error::new(
                "EINVALIDPACKAGENAME",
                "could not detect node name from path or package",
            ));
        }
        // Link._loadDeps is a no-op. A virtual root copies its source
        // edges below, including dev declarations only if already loaded.
        let load_dev = (link.is_none() && source.is_none()).then_some(path.is_some());
        Ok(Self {
            node: standalone(name, pkg, &options, source.is_none(), load_dev)?,
            path: path.map(Path::to_owned),
            link,
            dummy: false,
            options,
            source_reference: source.map(str::to_owned),
            query_context: Default::default(),
        })
    }

    /// Preserve the Link constructor's own metadata separately from the
    /// live target's manifest. Moving a link keeps its realpath unchanged.
    pub fn from_link(
        base: &Path,
        link: crate::Link<'_>,
        package: Value,
        is_store_link: bool,
    ) -> Result<Self, Error> {
        let path = base.join(&link.node().location);
        let state = LinkState {
            realpath: base.join(&link.target().location),
            is_store_link,
        };
        Self::construct(
            Some(&path),
            None,
            package,
            DetachedOptions::default(),
            None,
            Some(state),
        )
    }

    pub fn is_store_link(&self) -> Option<bool> {
        self.link.as_ref().map(|state| state.is_store_link)
    }

    /// Create a virtual root using the original node's loaded declarations.
    /// Project dev edges survive, while a dependency cannot gain dev edges
    /// merely by becoming the temporary root of a peer group.
    pub fn from_reference(path: &Path, source: &Node) -> Result<Self, Error> {
        let options = DetachedOptions {
            legacy_peer_deps: source.legacy_peer_deps,
            ..Default::default()
        };
        let mut root = Self::construct(
            Some(path),
            None,
            source.query_manifest(false).into_owned(),
            options,
            Some(&source.location),
            None,
        )?;
        root.node.edges_out.clone_from(&source.edges_out);
        for edge in root.node.edges_out.values_mut() {
            edge.from.clear();
            edge.to = None;
        }
        Ok(root)
    }

    pub fn dummy(path: &Path) -> Result<Self, Error> {
        let mut node = Self::new(Some(path), None, json!({}))?;
        node.dummy = true;
        Ok(node)
    }

    pub fn is_dummy(&self) -> bool {
        self.dummy
    }

    pub fn initial_flags(&self) -> Flags {
        if self.dummy {
            Flags::default()
        } else {
            Flags::RESET
        }
    }

    pub fn node(&self) -> &Node {
        &self.node
    }

    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// Non-link nodes always have the same path and realpath.
    pub fn realpath(&self) -> Option<&Path> {
        self.link
            .as_ref()
            .map(|state| state.realpath.as_path())
            .or_else(|| self.path())
    }

    pub fn options(&self) -> &DetachedOptions {
        &self.options
    }

    /// Location of the original node used to construct a virtual root.
    pub fn source_reference(&self) -> Option<&str> {
        self.source_reference.as_deref()
    }

    pub fn record_error(&mut self, error: Error) {
        self.node.errors.push(error);
    }

    pub fn set_package(&mut self, package: Value) -> Result<(), Error> {
        if !package.is_object() {
            return Err(Error::new(
                "EINVALIDPACKAGEDATA",
                "setting Node.package to non-object",
            ));
        }
        let source = self.source_reference();
        let load_dev = self.path.is_some() && source.and_then(super::package_parent).is_none();
        let mut next = standalone(
            self.node.name.clone(),
            package,
            &self.options,
            false,
            self.link.is_none().then_some(load_dev),
        )?;
        next.errors = std::mem::take(&mut self.node.errors);
        self.node = next;
        Ok(())
    }

    /// Only an immediate node_modules entry changes the installation name.
    pub fn change_path(&mut self, path: &Path) {
        let normalized = path.to_string_lossy().replace('\\', "/");
        let path = Path::new(&normalized);
        if let Some(name) = folder_name(path) {
            let parent = if name.contains('/') {
                path.parent().and_then(Path::parent)
            } else {
                path.parent()
            };
            let directory = parent.and_then(Path::file_name);
            if directory == Some(std::ffi::OsStr::new("node_modules")) {
                self.node.name = name;
            }
        }
        self.path = Some(path.into());
    }

    /// A child assigned to a link belongs to its physical target. Reject
    /// collisions rather than implicitly replacing a different provider.
    pub fn attach(self, tree: &mut Tree, parent: &str) -> Result<String, Error> {
        let owner = tree
            .inventory
            .get(parent)
            .ok_or_else(|| Error::new("ENOENT", parent))?;
        let owner = owner.target.as_deref().unwrap_or(parent);
        let Some(node) = tree.inventory.get(owner) else {
            return Err(Error::new("EMISSINGTARGET", owner));
        };
        let name = &self.node.name;
        let invalid = name.split('/').any(|s| matches!(s, "." | ".." | ""));
        if self.dummy
            || self.link.is_some()
            || invalid
            || name.contains(['\\', ':', '\0'])
            || node.target.is_some()
            || !modpkg_validate_npm_package_name::validate(name).valid_for_old_packages
        {
            return Err(Error::new("EINVALIDLOCATION", name));
        }
        let location = if owner.is_empty() {
            format!("node_modules/{name}")
        } else {
            format!("{owner}/node_modules/{name}")
        };
        if tree.inventory.get(&location).is_some() {
            return Err(Error::new("EEXIST", location));
        }
        let legacy = self.node.legacy_peer_deps || tree.legacy_peer_deps;
        let mut child = Node::for_install(&location, self.node.package, legacy)?;
        child.manifest_name = self.node.manifest_name;
        child.manifest_name.restore(&mut child.package);
        child.errors = self.node.errors;
        tree.inventory.add(child);
        if let Err(error) = tree.reload_edges() {
            tree.inventory.delete(&location);
            tree.reload_edges()?;
            return Err(error);
        }
        Ok(location)
    }
}

impl Node {
    /// Old npm recorded absolute local archive paths with the installation
    /// directory. A relocated checkout must consult its lockfile instead.
    pub(crate) fn legacy_resolved(&self) -> Option<&str> {
        let raw = self.package["_resolved"].as_str()?;
        if raw.is_empty() || self.obsolete_file_url(raw) {
            return None;
        }
        Some(raw)
    }

    fn obsolete_file_url(&self, url: &str) -> bool {
        url.starts_with("file:") && crate::node::truthy(&self.package["_where"])
    }

    pub fn resolved_from(&self, base: &Path) -> Option<String> {
        if let Some(url) = self.package["resolved"].as_str().filter(|s| !s.is_empty()) {
            return Some(url.to_owned());
        }
        self.legacy_resolved()?;
        let url = consistent_resolve(self.package.get("_resolved"), base, None, false)?;
        (!self.obsolete_file_url(&url)).then_some(url)
    }

    pub fn package_integrity(&self) -> Option<&str> {
        self.package["integrity"]
            .as_str()
            .filter(|s| !s.is_empty())
            .or_else(|| self.package["_integrity"].as_str())
    }
}

impl Tree {
    pub fn is_descendant_of(&self, location: &str, ancestor: &Node) -> bool {
        self.ancestry(location)
            .any(|node| std::ptr::eq(node, ancestor))
    }

    pub fn node_depth(&self, location: &str, global: bool) -> Option<usize> {
        let top = self.top_node(location, global)?;
        let depth = self
            .ancestry(location)
            .position(|node| std::ptr::eq(node, top))?;
        Some(depth + usize::from(self.lookup_parent_slot(top).is_some()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // npm/cli 7acc3775 test/node.js "do not rely on legacy _resolved
    // for file: nodes". npm 11.21.3 checks _where for truthiness even
    // when it is not a path, after normalizing the legacy resolution.
    #[test]
    fn legacy_file_pins_respect_non_string_origin_markers() {
        let base = Path::new(".");
        for (origin, stale) in [
            (json!(null), false),
            (json!(""), false),
            (json!(false), false),
            (json!(0), false),
            (json!("/old"), true),
            (json!(true), true),
            (json!(1), true),
            (json!([]), true),
            (json!({}), true),
        ] {
            for source in ["file:lib", "./lib", "https://example.test/a.tgz"] {
                let pkg = json!({"name":"a","_where":origin,"_resolved":source});
                let node = Node::new("node_modules/a", pkg).unwrap();
                assert_eq!(
                    node.resolved_from(base).is_none(),
                    stale && !source.starts_with("https:"),
                    "{origin} {source}"
                );
            }
        }
    }

    // npm/cli@7acc3775 lib/node.js _loadDeps and build-ideal-tree.js
    // #virtualRoot. Replacing the package still checks the source top.
    #[test]
    fn virtual_dependency_skips_disabled_declarations_before_validation() {
        for legacy in [false, true] {
            let peer = if legacy { json!(21) } else { json!("2") };
            let package = json!({
                "version":"1.0.0","dependencies":{"keep":"1"},
                "devDependencies":{"skip":42},"peerDependencies":{"peer":peer}
            });
            let source_path = "node_modules/source";
            let mut source = Node::for_install(source_path, package.clone(), legacy).unwrap();
            source.manifest_name = crate::node::ManifestName::Absent;
            let path = Path::new("project/virtual");
            let mut root = DetachedNode::from_reference(path, &source).unwrap();
            assert_eq!(root.node().package, package);
            let edges = &root.node().edges_out;
            assert!(edges.contains_key("keep"));
            assert!(!edges.contains_key("skip"));
            assert_eq!(edges.contains_key("peer"), !legacy);
            assert!(edges.values().all(|edge| edge.from.is_empty()));
            root.set_package(json!({
                "version":"2.0.0","devDependencies":{"no":12},"dependencies":{"after":"1"}
            }))
            .unwrap();
            assert_eq!(root.node().edges_out.len(), 1);
            assert!(root.node().edges_out.contains_key("after"));
        }
    }

    // npm/cli 7acc3775 lib/node.js _loadDeps, parent and fsParent.
    // Attaching a legacy node must not create previously disabled peers.
    #[test]
    fn legacy_peer_mode_survives_attachment_and_manifest_replacement() {
        let base = Path::new("project");
        let path = base.join("owner");
        for physical in [false, true] {
            for spec in [json!("*"), json!(31)] {
                let options = DetachedOptions {
                    legacy_peer_deps: true,
                    ..Default::default()
                };
                let mut node =
                    DetachedNode::with_options(Some(&path), None, json!({}), options).unwrap();
                let package = json!({
                    "name":"owner","version":"1.0.0","dependencies":{"leaf":"1"},
                    "peerDependencies":{"peer":spec}
                });
                node.set_package(package.clone()).unwrap();
                let empty = crate::Arborist::build_ideal_tree(json!({}), |_| unreachable!());
                let mut tree = empty.unwrap();
                let location = if physical {
                    node.attach_fs(&mut tree, base, "").unwrap()
                } else {
                    node.attach(&mut tree, "").unwrap()
                };
                let attached = tree.inventory.get(&location).unwrap();
                assert_eq!(attached.package, package);
                assert!(attached.edges_out.contains_key("leaf"));
                assert!(!attached.edges_out.contains_key("peer"));
            }
        }
    }

    #[test]
    fn detached_options_preserve_manifest_and_filter_edges() {
        let options = DetachedOptions {
            install_links: true,
            is_in_store: true,
            legacy_peer_deps: true,
            npm_extension_applied: Some(json!({"name": "local"})),
            package_extensions_applied: Some(json!(["root@*"])),
            patched: Some(json!({"path": "fix.patch"})),
        };
        let package = json!({
            "name": "root",
            "dependencies": {"dep": "1"},
            "devDependencies": {"dep": "2", "dev": "*"},
            "peerDependencies": {"peer": "*"}
        });
        let path = Path::new("/project/root");
        let mut root =
            DetachedNode::with_options(Some(path), None, package.clone(), options).unwrap();
        for version in ["1", "2"] {
            let mut next = package.clone();
            next["version"] = json!(version);
            root.set_package(next.clone()).unwrap();
            let node = root.node();
            assert_eq!(node.package, next);
            assert_eq!(node.edges_out.len(), 1);
            assert_eq!(node.edges_out["dep"].spec, "1");
        }
        let state = root.options();
        assert!(state.install_links);
        assert_eq!(state.npm_extension_applied, Some(json!({"name": "local"})));
        assert_eq!(state.package_extensions_applied, Some(json!(["root@*"])));
        assert_eq!(state.patched, Some(json!({"path": "fix.patch"})));
        let source = Node::new("node_modules/dep", json!({"name": "dep"})).unwrap();
        let virtual_root = DetachedNode::from_reference(path, &source).unwrap();
        assert_eq!(virtual_root.source_reference(), Some("node_modules/dep"));
    }
}

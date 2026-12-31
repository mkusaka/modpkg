//! Node.explain from npm/cli workspaces/arborist/lib/node.js.
//! Explanations borrow a fixed tree. Dropping the session before editing
//! the inventory prevents stale cached results after package changes.
use crate::{Edge, Node, Tree};
use modpkg_npm_package_arg::{Kind, PackageSpec};
use serde_json::{json, Value};
use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::rc::Rc;

/// loadFSTree waits for loadFSChildren to attach all siblings before
/// descending into their nested node_modules. Scope directories are not
/// another dependency level. Keep a workspace target beside its link.
pub fn actual_scan_depth(location: &str) -> usize {
    location.matches("/node_modules/").count()
}

// Node's fs.open errors expose libuv numbers (deps/uv/include/uv/errno.h).
fn open_errno(code: &str) -> Option<i32> {
    match (code, cfg!(windows)) {
        ("ENOENT", false) => Some(-2),
        ("ENOENT", true) => Some(-4058),
        ("EACCES", false) => Some(-13),
        ("EACCES", true) => Some(-4092),
        ("ENOTDIR", false) => Some(-20),
        ("ENOTDIR", true) => Some(-4052),
        _ => None,
    }
}

impl Node {
    // A project without a name still has an installation identity. It is not
    // an enumerable manifest field in npm query or the short JSON listing.
    pub fn project_name(&self, cwd: &Path) -> String {
        let declared = self.declared_name().filter(|name| !name.is_empty());
        if let Some(name) = declared.filter(|_| self.location.is_empty()) {
            name.to_owned()
        } else if self.name.is_empty() {
            super::detached::folder_name(cwd).unwrap_or_default()
        } else {
            self.name.clone()
        }
    }

    /// loadVirtual assigns an absolute file resolution to the node while
    /// preserving the relative package field used by ls --long.
    pub fn virtual_file_resolution(&self, root: &Path) -> Option<String> {
        let resolved = self.package.get("resolved")?;
        resolved.as_str()?.strip_prefix("file:")?;
        self.virtual_resolution(root)
    }

    /// loadVirtual.#loadNode normalizes all resolutions, including hosted
    /// Git shortcuts and bare archive paths, without rewriting the manifest.
    pub fn virtual_resolution(&self, root: &Path) -> Option<String> {
        let source = self.package.get("resolved");
        // Node's constructor falls back to package._resolved after
        // loadVirtual normalized the lock field. Ignore obsolete local
        // paths from another checkout when the package includes _where.
        let url = crate::consistent_resolve::consistent_resolve(source, root, None, false)
            .filter(|url| !url.is_empty())
            .or_else(|| self.resolved_from(root))?;
        // read_actual canonicalizes the project directory. npm exposes a
        // normal drive letter, not Windows' internal verbatim prefix.
        #[cfg(windows)]
        if let Some(path) = url.strip_prefix(r"file:\\?\").filter(|path| {
            path.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
                && path.get(1..3) == Some(r":\")
        }) {
            return Some(format!("file:{path}"));
        }
        Some(url)
    }

    /// Match an ls operand using the same absolute file URL that Arborist
    /// exposes for an installed tarball. This is a lexical display comparison,
    /// not an authorization to open or install the archive.
    pub fn inspection_tarball(&self, root: &Path, spec: &PackageSpec) -> bool {
        if self.target.is_some()
            || spec.kind != Kind::File
            || spec.name.as_ref().is_some_and(|name| name != &self.name)
        {
            return false;
        }
        let Some(expected) = &spec.fetch_spec else {
            return false;
        };
        self.virtual_file_resolution(root).is_some_and(|url| {
            url.replace('\\', "/") == format!("file:{}", expected.replace('\\', "/"))
        })
    }

    /// A public lock can supply an absolute file URL while a hidden lock
    /// still contains a relative path. Only project-root archive requests
    /// have the project itself as their unambiguous resolution base.
    pub fn inspection_root_tarball(&self, root: &Path, edge: &Edge) -> bool {
        edge.from.is_empty()
            && edge.to.as_ref() == Some(&self.location)
            && edge.override_key.is_none()
            && edge.raw_spec == edge.spec
            && self.override_context.is_none()
            && !self.inert()
            && crate::arborist::local::is_tarball(&edge.spec)
            && modpkg_npm_package_arg::resolve(Some(&edge.name), &edge.spec, root)
                .is_ok_and(|spec| self.inspection_tarball(root, &spec))
    }

    // The graph can infer an install name and a download URL. Attribute
    // selectors see only the declarations, including explicit null values.
    pub(crate) fn query_manifest(&self, lock_only: bool) -> Cow<'_, Value> {
        let restore = !lock_only
            && self.separate_pins
            && (self.package.get("resolved").is_some() || self.package.get("integrity").is_some());
        if self.manifest_name == super::ManifestName::Declared && !restore {
            return Cow::Borrowed(&self.package);
        }
        let mut data = self.package.clone();
        self.manifest_name.restore(&mut data);
        // Query attributes read the manifest. The command appends the
        // resolved URL separately after path and realpath in the result.
        if restore {
            let pins = self.sources.as_ref().and_then(|s| s.declared_pins.as_deref());
            for key in ["resolved", "integrity"] {
                if let Some(value) = pins.and_then(|p| p.get(key)) {
                    data[key] = value.clone();
                } else if let Some(map) = data.as_object_mut() {
                    map.shift_remove(key);
                }
            }
        }
        Cow::Owned(data)
    }

    pub fn inspection_manifest(&self, cwd: &Path, lock_only: bool) -> Result<Value, String> {
        // loadActual reads normalized manifests. loadVirtual uses the lock
        // record for registry nodes, then Node.syncNormalize in both cases.
        // This display pass must not scan bin directories or mutate the tree.
        let mut package = modpkg_package_json::PackageJson::create(cwd);
        package.content = self.query_manifest(lock_only).into_owned();
        // loadVirtual.#loadNode supplies nameFromFolder before the synchronous
        // normalizer derives _id, even when the root manifest is empty.
        // A live self-link can have restored an intentionally empty name
        // after folder inference. Only fill a genuinely unnamed root here.
        if lock_only && self.location.is_empty() && self.name.is_empty() {
            package.content["name"] = json!(self.project_name(cwd));
        }
        if !lock_only || self.location.is_empty() {
            package.normalize_steps(&["_attributes", "bin"], None)?;
        }
        package.sync_normalize()?;
        Ok(package.content)
    }
}

struct Reference {
    explanation: Rc<Value>,
    installing: Value,
}

impl Tree {
    /// loadActual first reads node_modules, including physical link targets.
    /// setWorkspaces rebuilds the root edges before loading any remaining
    /// member directories. Synthetic links cannot move those parents earlier.
    pub fn workspace_parent_phase(&self, source: &str, physical_count: usize) -> u8 {
        if source.is_empty() {
            return 2;
        }
        if source.starts_with("node_modules/") {
            return 0;
        }
        if self.inventory.query("realpath", Some(source)).any(|node| {
            node.target.is_some()
                && self
                    .inventory
                    .nodes
                    .get_index_of(&node.location)
                    .is_some_and(|index| index < physical_count)
        }) {
            1
        } else {
            3
        }
    }
}

#[derive(Default)]
struct Command {
    fields: HashMap<String, Value>,
    cycle_edges: RefCell<HashSet<(usize, usize)>>,
}

pub struct Explainer<'a> {
    command: Option<Command>,
    tree: &'a Tree,
    base: &'a Path,
    source: Option<Reference>,
    cache: RefCell<HashMap<String, Rc<Value>>>,
    remaining: Cell<usize>,
    workspace_pass: Option<usize>,
}

impl<'a> Explainer<'a> {
    pub fn new(tree: &'a Tree, base: &'a Path) -> Self {
        Self {
            command: None,
            tree,
            base,
            source: None,
            cache: RefCell::new(HashMap::new()),
            remaining: Cell::new(100_000),
            workspace_pass: None,
        }
    }

    /// Preserve the actual workspace loading phases when rendering a command.
    pub fn with_actual_order(mut self, physical_count: usize) -> Self {
        if self
            .tree
            .root()
            .is_some_and(|node| node.package.get("workspaces").is_some())
        {
            self.workspace_pass = Some(physical_count);
        }
        self
    }

    /// A peer group uses the real source's explanation at its virtual root.
    pub fn with_source(mut self, source: &Self, location: &str) -> Result<Self, String> {
        let node = source.node(location)?;
        let path = if location.is_empty() {
            source.base.to_path_buf()
        } else {
            source.base.join(location)
        };
        // A virtual root inherits the source's actual package object.
        // JSON omits missing fields but preserves an explicit null.
        let manifest = node.query_manifest(false);
        let mut installing = json!({});
        for key in ["name", "version"] {
            if let Some(value) = manifest.get(key) {
                installing[key] = value.clone();
            }
        }
        installing["path"] = json!(path);
        self.source = Some(Reference {
            explanation: source.explain(location)?,
            installing,
        });
        Ok(self)
    }

    fn node(&self, location: &str) -> Result<&Node, String> {
        self.tree
            .inventory
            .get(location)
            .ok_or_else(|| format!("ENOENT: {location}"))
    }

    pub fn explain(&self, location: &str) -> Result<Rc<Value>, String> {
        if location.is_empty() {
            if let Some(source) = &self.source {
                return Ok(source.explanation.clone());
            }
        }
        if let Some(value) = self.cache.borrow().get(location) {
            return Ok(value.clone());
        }
        let node = self.node(location)?;
        let why = self.visit(node, &mut HashSet::new(), None, true, None)?;
        let value = Rc::new(why);
        self.cache
            .borrow_mut()
            .insert(location.to_owned(), value.clone());
        Ok(value)
    }

    /// Explain a hypothetical request in the context of its own tree.
    /// This answer must not replace the node's ordinary cached dependents.
    pub fn explain_via(&self, loc: &str, origin: &Self, edge: &Edge) -> Result<Value, String> {
        let node = self.node(loc)?;
        self.visit(node, &mut HashSet::new(), Some((origin, edge)), true, None)
    }

    /// The command adds its own flags and serializes ordinary JS errors as {}.
    /// Avoid caching another copy of every selected result.
    pub fn command_node(&self, location: &str) -> Result<Value, String> {
        self.visit(self.node(location)?, &mut HashSet::new(), None, false, None)
    }

    /// npm decorates selected Node.explain() objects in place. Nested
    /// references see the same flags and the first traversal's cycle cuts.
    /// Retain just those cuts, so repeated output still consumes the same
    /// depth and node budgets and we never store copies of entire subtrees.
    pub fn command_nodes(mut self, entries: Vec<(&str, Value)>) -> Result<Vec<Value>, String> {
        let mut command = Command::default();
        let mut locations = Vec::with_capacity(entries.len());
        for (location, fields) in entries {
            locations.push(location);
            command.fields.insert(location.to_owned(), fields);
        }
        self.command = Some(command);
        locations
            .into_iter()
            .map(|loc| self.command_node(loc))
            .collect()
    }

    fn decorate(&self, node: &Node, mut value: Value) -> Value {
        if let Some(fields) = self
            .command
            .as_ref()
            .and_then(|c| c.fields.get(&node.location))
            .and_then(Value::as_object)
        {
            if let Some(object) = value.as_object_mut() {
                object.extend(fields.clone());
            }
        }
        value
    }

    fn dependent(&self, parent: &Node, edge: &Edge, from: Value, error: Option<&str>) -> Value {
        if !edge.workspace() {
            return parent.explain_edge(edge, Some(from), error);
        }
        // Edge.explain compares the displayed spec and rawSpec. Expand
        // the original workspace path using the edge owner's project,
        // including for an explicit edge passed to Node.explain.
        let mut displayed = edge.clone();
        displayed.raw_spec = edge.display_raw_spec(self.base).into_owned();
        displayed.spec = edge.display_spec(self.base).into_owned();
        parent.explain_edge(&displayed, Some(from), error)
    }

    fn visit(
        &self,
        node: &Node,
        seen: &mut HashSet<String>,
        via: Option<(&Self, &Edge)>,
        details: bool,
        previous: Option<&Node>,
    ) -> Result<Value, String> {
        if seen.len() > 100 || self.remaining.get() == 0 {
            return Err("E2BIG: dependency explanation too large".into());
        }
        self.remaining.set(self.remaining.get() - 1);
        if node.location.is_empty() {
            return match &self.source {
                Some(source) => Ok((*source.explanation).clone()),
                None => Ok(self.decorate(node, json!({"location":self.base}))),
            };
        }
        let tree = self.tree;
        // A linked project has two project roots. The physical target
        // reports its own path without traversing the incoming root link.
        if tree.is_project_root(node) {
            let path = self.base.join(&node.location);
            return Ok(self.decorate(node, json!({"location":path})));
        }
        // Node.isTop uses the attached parent. A physical package inside
        // another package or an orphaned child slot may have no parent.
        // Node.packageName returns the raw truthy value, even when it
        // cannot be used as a registry identity or a selector name.
        let name = node.manifest_name_value().filter(|v| super::truthy(v));
        let mut result = if tree.is_top_for_peers(node) {
            json!({"name":name})
        } else {
            json!({"name":node.name})
        };
        if let Some(version) = node.package.get("version") {
            result["version"] = version.clone();
        }
        let invalid = name.is_none() || !super::truthy(&node.package["version"]);
        if !details && (invalid || !node.errors.is_empty()) {
            // JSON.stringify keeps the order of errors. A plain Error's
            // message is non-enumerable, so it contributes an empty object.
            let mut path = self.base.to_owned();
            // #loadFSNode calls PackageJson.normalize(real) even when
            // the explanation belongs to the logical link slot.
            let real = node.target.as_deref().unwrap_or(&node.location);
            path.extend(real.split('/'));
            path.push("package.json");
            let mut errors = Vec::new();
            for error in &node.errors {
                let item = if let Some(position) = error.json_position {
                    json!({"position":position,"code":"EJSONPARSE","systemError":{},"path":path})
                } else if let Some(errno) = open_errno(error.code) {
                    json!({"errno":errno,"code":error.code,"syscall":"open","path":path})
                } else {
                    json!({})
                };
                errors.push(item);
            }
            if errors.is_empty() {
                errors.push(json!({}));
            }
            result["errors"] = Value::Array(errors);
            result["package"] = node.inspection_manifest(self.base, false)?;
        }
        if details {
            if !node.errors.is_empty() || invalid {
                result["package"] = node.query_manifest(false).into_owned();
                result["errors"] = if node.errors.is_empty() {
                    json!([{"message":"invalid package: lacks name and/or version"}])
                } else {
                    Value::Array(
                        node.errors
                            .iter()
                            .map(|err| json!({"message":err.message}))
                            .collect(),
                    )
                };
            }
            if let Some(source) = &self.source {
                result["whileInstalling"] = source.installing.clone();
            }
        }
        if let (Some(command), Some(previous)) = (&self.command, previous) {
            let inventory = &tree.inventory.nodes;
            let edge = (
                inventory
                    .get_index_of(&previous.location)
                    .ok_or("ENOENT: missing explanation source")?,
                inventory
                    .get_index_of(&node.location)
                    .ok_or("ENOENT: missing explanation target")?,
            );
            if seen.contains(&node.location) {
                command.cycle_edges.borrow_mut().insert(edge);
                return Ok(result);
            }
            if command.cycle_edges.borrow().contains(&edge) {
                return Ok(result);
            }
        }
        if !seen.insert(node.location.clone()) {
            return Ok(result);
        }
        result["location"] = json!(node.location);
        result["isWorkspace"] = if let Some(edge) = tree.workspace_edge_for(node) {
            match edge.to.as_deref().and_then(|loc| tree.inventory.get(loc)) {
                Some(link) => {
                    let target = link.target.as_ref() == Some(&node.location);
                    json!(target || link.location == node.location)
                }
                None => Value::Null,
            }
        } else {
            json!(false)
        };
        let mut dependents = Vec::new();
        if let Some((origin, edge)) = via {
            let parent = origin.node(&edge.from)?;
            let from = origin.visit(parent, seen, None, details, Some(node))?;
            let error = origin.tree.edge_error(edge);
            dependents.push(origin.dependent(parent, edge, from, error));
        } else {
            // Virtual graph construction can connect incoming edges in
            // traversal order. Explain parents in package insertion order,
            // as if npm had attached each Node to the root in turn.
            let mut incoming: Vec<_> = tree.live_incoming(node).collect();
            incoming.sort_by_key(|(_, edge)| {
                let source = &edge.from;
                let phase = self
                    .workspace_pass
                    .map_or(0, |count| tree.workspace_parent_phase(source, count));
                let depth = if self.command.is_some() {
                    actual_scan_depth(source)
                } else {
                    0
                };
                (phase, depth, tree.inventory.nodes.get_index_of(source))
            });
            for (parent, edge) in incoming {
                let error = tree.edge_error(edge).filter(|error| {
                    details || *error != "INVALID" || !node.inspection_root_tarball(self.base, edge)
                });
                if error.is_some() && !tree.is_project_root(parent) {
                    continue;
                }
                let from = self.visit(parent, seen, None, details, Some(node))?;
                dependents.push(self.dependent(parent, edge, from, error));
            }
        }
        result["dependents"] = Value::Array(dependents);
        let mut links = vec![];
        for link in tree
            .inventory
            .query("realpath", Some(&node.location))
            .filter(|link| link.target.as_ref() == Some(&node.location))
        {
            links.push(self.visit(link, seen, via, details, Some(node))?);
        }
        if !links.is_empty() {
            result["linksIn"] = Value::Array(links);
        }
        seen.remove(&node.location);
        // Node._explain builds linksIn by calling link[_explain] directly,
        // not link.explain(). This copy never acquires command-level flags
        // even if the link itself is also selected.
        if previous.is_some_and(|parent| node.target.as_ref() == Some(&parent.location)) {
            return Ok(result);
        }
        Ok(self.decorate(node, result))
    }
}

//! Node.explain from npm/cli workspaces/arborist/lib/node.js.
//! Explanations borrow a fixed tree. Dropping the session before editing
//! the inventory prevents stale cached results after package changes.
use crate::{Edge, EdgeType, Node, Tree};
use serde_json::{json, Value};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::rc::Rc;

impl Node {
    // A project without a name still has an installation identity. It is not
    // an enumerable manifest field in npm query or the short JSON listing.
    pub fn project_name(&self, cwd: &Path) -> String {
        if self.name.is_empty() {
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
        crate::consistent_resolve::consistent_resolve(Some(resolved), root, None, false)
    }

    pub fn inspection_manifest(&self, cwd: &Path, lock_only: bool) -> Result<Value, String> {
        // loadActual reads normalized manifests. loadVirtual uses the lock
        // record for registry nodes, then Node.syncNormalize in both cases.
        // This display pass must not scan bin directories or mutate the tree.
        let mut package = modpkg_package_json::PackageJson::create(cwd);
        package.content = self.package.clone();
        match self.manifest_name {
            super::ManifestName::Declared => {}
            super::ManifestName::Absent => {
                if let Some(map) = package.content.as_object_mut() {
                    map.shift_remove("name");
                }
            }
            super::ManifestName::Null => package.content["name"] = Value::Null,
        }
        // loadVirtual.#loadNode supplies nameFromFolder before the synchronous
        // normalizer derives _id, even when the root manifest is empty.
        if lock_only && self.location.is_empty() && self.package_name().is_empty() {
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

pub struct Explainer<'a> {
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
        self.source = Some(Reference {
            explanation: source.explain(location)?,
            installing: json!({
                "name":node.package_name(),
                "version":node.version,
                "path":path
            }),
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
        let why = self.visit(node, &mut HashSet::new(), None, true)?;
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
        self.visit(node, &mut HashSet::new(), Some((origin, edge)), true)
    }

    /// The command adds its own flags and serializes ordinary JS errors as {}.
    /// Avoid caching another copy of every selected result.
    pub fn command_node(&self, location: &str) -> Result<Value, String> {
        self.visit(self.node(location)?, &mut HashSet::new(), None, false)
    }

    fn visit(
        &self,
        node: &Node,
        seen: &mut HashSet<String>,
        via: Option<(&Self, &Edge)>,
        details: bool,
    ) -> Result<Value, String> {
        if seen.len() > 100 || self.remaining.get() == 0 {
            return Err("E2BIG: dependency explanation too large".into());
        }
        self.remaining.set(self.remaining.get() - 1);
        if node.location.is_empty() {
            return match &self.source {
                Some(source) => Ok((*source.explanation).clone()),
                None => Ok(json!({"location":self.base})),
            };
        }
        let tree = self.tree;
        let name = if node.is_top() {
            node.package_name()
        } else {
            &node.name
        };
        let mut result = json!({"name":name});
        if let Some(version) = &node.version {
            result["version"] = json!(version);
        }
        let invalid = node.package_name().is_empty() || node.version().is_empty();
        if !details && (invalid || node.declared_name().is_none()) && node.errors.is_empty() {
            // Node._explain creates an ordinary Error for an incomplete
            // manifest. Its message is not enumerable in JSON.stringify.
            result["errors"] = json!([{}]);
            result["package"] = node.inspection_manifest(self.base, false)?;
        }
        if !details
            && node
                .errors
                .iter()
                .any(|e| e.code == "ENOENT" || e.json_position.is_some())
        {
            // Node's fs error exposes these fields to JSON.stringify, but
            // the localized message and stack are not enumerable.
            let mut path = self.base.to_owned();
            path.extend(node.location.split('/'));
            path.push("package.json");
            result["errors"] =
                if let Some(position) = node.errors.iter().find_map(|e| e.json_position) {
                    json!([{"position":position,"code":"EJSONPARSE","systemError":{},"path":path}])
                } else {
                    let errno = if cfg!(windows) { -4058 } else { -2 };
                    json!([{"errno":errno,"code":"ENOENT","syscall":"open","path":path}])
                };
            result["package"] = node.inspection_manifest(self.base, false)?;
        }
        if details {
            if !node.errors.is_empty() || invalid {
                result["package"] = node.package.clone();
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
        if !seen.insert(node.location.clone()) {
            return Ok(result);
        }
        result["location"] = json!(node.location);
        result["isWorkspace"] = match tree
            .root()
            .and_then(|root| root.edges_out.get(node.package_name()))
        {
            Some(edge) if edge.kind == EdgeType::Workspace => {
                match edge.to.as_deref().and_then(|loc| tree.inventory.get(loc)) {
                    Some(link) => {
                        let target = link.target.as_ref() == Some(&node.location);
                        json!(target || link.location == node.location)
                    }
                    None => Value::Null,
                }
            }
            _ => json!(false),
        };
        let mut dependents = Vec::new();
        if let Some((origin, edge)) = via {
            let parent = origin.node(&edge.from)?;
            let from = origin.visit(parent, seen, None, details)?;
            let error = origin.tree.edge_error(edge);
            dependents.push(parent.explain_edge(edge, Some(from), error));
        } else {
            // Virtual graph construction can connect incoming edges in
            // traversal order. Explain parents in package insertion order,
            // as if npm had attached each Node to the root in turn.
            let mut incoming: Vec<_> = node.edges_in.iter().collect();
            incoming.sort_by_key(|(source, _)| {
                let phase = self
                    .workspace_pass
                    .map_or(0, |count| tree.workspace_parent_phase(source, count));
                (phase, tree.inventory.nodes.get_index_of(source))
            });
            for (source, key) in incoming {
                let Some(parent) = tree.inventory.get(source) else {
                    continue;
                };
                let Some(edge) = parent.edges_out.get(key) else {
                    continue;
                };
                let error = tree.edge_error(edge);
                if error.is_some() && !source.is_empty() {
                    continue;
                }
                let from = self.visit(parent, seen, None, details)?;
                let mut why = parent.explain_edge(edge, Some(from), error);
                if edge.workspace() {
                    why["spec"] = json!(edge.display_spec(self.base));
                }
                dependents.push(why);
            }
        }
        result["dependents"] = Value::Array(dependents);
        if node.is_top() || details {
            let mut links = vec![];
            for (_, link) in tree
                .inventory
                .iter()
                .filter(|(_, n)| n.target.as_ref() == Some(&node.location))
            {
                links.push(self.visit(link, seen, None, details)?);
            }
            if !links.is_empty() {
                result["linksIn"] = Value::Array(links);
            }
        }
        seen.remove(&node.location);
        Ok(result)
    }
}

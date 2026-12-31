//! Structured graph inspection corresponding to Arborist lib/printable.js.
//! Maps and sets become ordered objects and arrays. A second encounter with
//! a node prints only its location, including through cyclic directory links.
use crate::{Edge, Flags, Node, Tree};
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
    fmt,
    path::Path,
};

static ENGLISH: std::sync::LazyLock<icu_collator::CollatorBorrowed<'static>> =
    std::sync::LazyLock::new(|| {
        icu_collator::Collator::try_new(icu_locale_core::locale!("en").into(), Default::default())
            .expect("compiled English collation data")
    });

/// English collation shared with CLI lists sorted by npm's locale comparator.
pub fn compare_english(left: &str, right: &str) -> std::cmp::Ordering {
    ENGLISH.compare(left, right)
}

fn display(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

// Resolve leading parent components for graph locations without consulting
// the host filesystem. The display base may itself be a virtual path.
fn display_location(base: &Path, location: &str) -> String {
    let mut resolved = base.to_owned();
    for part in location.split('/').filter(|part| !part.is_empty()) {
        if part == ".." {
            // Node path.resolve clamps at the root and retains any
            // unmatched parent segments of a relative display prefix.
            if resolved.file_name().is_some() {
                resolved.pop();
            } else if !resolved.has_root() {
                resolved.push(part);
            }
        } else if part != "." {
            resolved.push(part);
        }
    }
    display(&resolved)
}

fn diagnostic(code: &str, path: Option<&str>) -> Value {
    let mut error = json!({"code":code});
    if let Some(path) = path.filter(|p| !p.is_empty()) {
        error["path"] = path.into();
    }
    error
}

#[derive(Default)]
struct Children<'a> {
    packages: Vec<&'a Node>,
    folders: Vec<&'a Node>,
}

/// A read-only graph view. Transient diagnostics belong to the operation
/// printing the tree, never to package.json or the lockfile.
pub struct Printable<'a> {
    tree: &'a Tree,
    preview: Option<&'a crate::arborist::IdealPreview>,
    base: &'a Path,
    children: HashMap<&'a str, Children<'a>>,
    flags: HashMap<&'a str, Flags>,
    errors: HashMap<String, Value>,
    error_paths: HashMap<String, HashMap<usize, String>>,
    conflicts: HashMap<String, HashSet<String>>,
}

impl Tree {
    pub fn printable(&self, base: &Path) -> Value {
        Printable::new(self, base).render("")
    }
}

impl crate::arborist::IdealPreview {
    pub fn printable(&self, base: &Path) -> Value {
        let mut view = Printable::new(self, base);
        view.preview = Some(self);
        view.render("")
    }
}

impl<'a> Printable<'a> {
    pub fn new(tree: &'a Tree, base: &'a Path) -> Self {
        let mut children: HashMap<&str, Children<'_>> = HashMap::new();
        for (loc, node) in tree.inventory.iter() {
            let Some(parent) = tree.ancestry(loc).nth(1) else {
                continue;
            };
            let group = children.entry(&parent.location).or_default();
            if node.in_node_modules() == Some(parent.location.as_str()) {
                group.packages.push(node);
            } else {
                group.folders.push(node);
            }
        }
        for group in children.values_mut() {
            let by_name = |a: &&Node, b: &&Node| ENGLISH.compare(&a.name, &b.name);
            let by_path = |a: &&Node, b: &&Node| {
                if a.location.starts_with("..") || b.location.starts_with("..") {
                    ENGLISH.compare(
                        &display_location(base, &a.location),
                        &display_location(base, &b.location),
                    )
                } else {
                    ENGLISH.compare(&a.location, &b.location)
                }
            };
            group.packages.sort_by(by_name);
            group.folders.sort_by(by_path);
        }
        Self {
            tree,
            preview: None,
            base,
            children,
            flags: tree
                .inspection_flags()
                .unwrap_or_else(|_| tree.calc_dep_flags(Flags::default()))
                .into_iter()
                .collect(),
            errors: HashMap::new(),
            error_paths: HashMap::new(),
            conflicts: HashMap::new(),
        }
    }

    /// Inspect intermediate resolution states before flags have settled.
    pub fn set_flags(&mut self, location: &str, flags: Flags) {
        if let Some(current) = self.flags.get_mut(location) {
            *current = flags;
        }
    }

    pub fn set_error(&mut self, location: &str, code: &str, path: Option<&str>) {
        self.errors.insert(location.into(), diagnostic(code, path));
    }

    pub fn set_error_path(&mut self, location: &str, index: usize, path: &Path) {
        self.error_paths
            .entry(location.into())
            .or_default()
            .insert(index, display(path));
    }

    pub fn mark_peer_conflict(&mut self, from: &str, name: &str) {
        let conflicts = self.conflicts.entry(from.into()).or_default();
        conflicts.insert(name.into());
    }

    pub fn render(&self, location: &str) -> Value {
        self.visit(location, &mut HashSet::new(), false)
    }

    /// A virtual root borrows its source's identity without a physical path.
    pub fn virtual_root(&self, location: &str) -> Value {
        let source = self.render(location);
        if source.is_null() {
            return source;
        }
        let mut root = json!({"path":null,"isProjectRoot":true});
        for key in ["name", "packageName", "version", "edgesOut"] {
            if let Some(value) = source.get(key) {
                root[key] = value.clone();
            }
        }
        self.add_flags(location, &mut root);
        root["sourceReference"] = source;
        root
    }

    fn add_flags(&self, loc: &str, out: &mut Value) {
        let f = self.flags[loc];
        for (field, enabled) in [
            ("extraneous", f.extraneous),
            ("dev", f.dev),
            ("optional", f.optional),
            ("devOptional", f.dev_optional && !f.dev && !f.optional),
            ("peer", f.peer),
        ] {
            if enabled {
                out[field] = true.into();
            }
        }
    }

    fn edge(&self, edge: &Edge, incoming: bool, compact: bool) -> Value {
        let spec = if edge.workspace() {
            let raw = edge.raw_spec.as_str();
            let path = raw.strip_prefix("file:").unwrap_or(raw);
            format!("file:{}", display(&self.base.join(path)))
        } else if let Some(archive) = edge
            .raw_spec
            .strip_prefix("file:")
            .map(|file| {
                // Preserve the verbatim drive prefix of canonical Windows
                // paths when converting a portable file URL back to a path.
                #[cfg(windows)]
                let file = file.replace('/', r"\");
                std::path::PathBuf::from(file)
            })
            .filter(|p| {
                edge.from.is_empty()
                    && self.base.is_absolute()
                    && p.is_absolute()
                    && crate::arborist::local::is_tarball(&edge.raw_spec)
            })
        {
            // The installed node retains an absolute file URL. npm displays
            // the requesting edge relative to the physical prefix.
            format!("file:{}", crate::relpath::relpath(self.base, &archive))
        } else if edge.raw_spec.is_empty() {
            "*".to_owned()
        } else {
            edge.raw_spec.clone()
        };
        let kind = edge.kind.as_str();
        let name = &edge.name;
        let changed = edge.raw_spec != edge.spec;
        let target = edge
            .to
            .as_deref()
            .filter(|to| self.tree.inventory.get(to).is_some());
        let error = self.tree.edge_error(edge).filter(|code| {
            if *code != "INVALID" {
                return true;
            }
            if let Some(preview) = self.preview {
                return !preview.edge_valid(edge);
            }
            // dep-valid.js tarballValid compares resolved fetch paths. A
            // detached lock graph first gets its project base at render.
            let root = self.tree.inventory.known_root_path().unwrap_or(self.base);
            !target
                .and_then(|loc| self.tree.inventory.get(loc))
                .is_some_and(|node| node.inspection_root_tarball(root, edge))
        });
        let conflict = self
            .conflicts
            .get(&edge.from)
            .is_some_and(|keys| keys.contains(name));
        if compact {
            let mut text = format!("{kind} {name}@{spec}");
            if incoming {
                let from = edge.from.as_str();
                let from = if from.is_empty() { "\"\"" } else { from };
                text = format!("{from} {text}");
            } else {
                if changed {
                    text.push_str(&format!(" overridden:{}", edge.spec));
                }
                if let Some(to) = target.filter(|to| !to.is_empty()) {
                    text.push_str(&format!(" -> {to}"));
                }
            }
            if let Some(code) = error {
                text.push(' ');
                text.push_str(code);
            }
            if conflict {
                text.push_str(" peerConflicted");
            }
            return format!("{{{text}}}").into();
        }
        let mut item = json!({"type":kind,"name":name,"spec":spec});
        if changed {
            item["override"] = json!(edge.spec);
        }
        if let Some(code) = error {
            item["error"] = code.into();
        }
        if conflict {
            item["peerConflicted"] = true.into();
        }
        if incoming {
            item["from"] = json!(edge.from);
        } else {
            item["to"] = json!(target);
        }
        item
    }

    fn edges(&self, node: &Node, out: &mut Value, compact: bool) {
        let mut outgoing: Vec<_> = node.edges_out.values().collect();
        outgoing.sort_by(|a, b| ENGLISH.compare(&a.name, &b.name));
        for edge in outgoing {
            out["edgesOut"][&edge.name] = self.edge(edge, false, compact);
        }
        let mut incoming: Vec<_> = self.tree.live_incoming(node).collect();
        if !incoming.is_empty() {
            incoming.sort_by(|(_, a), (_, b)| ENGLISH.compare(&a.from, &b.from));
            out["edgesIn"] = Value::Array(
                incoming
                    .into_iter()
                    .map(|(_, edge)| self.edge(edge, true, compact))
                    .collect(),
            );
        }
        if let Some(members) = node.workspaces(Path::new("")) {
            for (name, path) in members {
                out["workspaces"][name] = display(&path).into();
            }
        }
    }

    fn details(&self, node: &Node, out: &mut Value) {
        let location = node.location.as_str();
        self.add_flags(location, out);
        if let Some(owner) = self.tree.bundler(location) {
            out["bundled"] = true.into();
            if !owner.location.is_empty() {
                out["bundler"] = json!(owner.location);
            }
        }
        if self.tree.is_project_root(node) {
            out["isProjectRoot"] = true.into();
        }
        if self.tree.is_workspace(node) {
            out["isWorkspace"] = true.into();
        }
        let bundles = node.package["bundleDependencies"].as_array();
        if let Some(names) = bundles.filter(|list| !list.is_empty()) {
            out["bundleDependencies"] = json!(names);
        }
        if let Some(error) = self.errors.get(location) {
            out["error"] = error.clone();
        }
        if !node.errors.is_empty() {
            let paths = self.error_paths.get(location);
            let errors = node.errors.iter().enumerate().map(|(index, error)| {
                let explicit = paths.and_then(|map| map.get(&index));
                // #loadFSNode records the real package.json path for
                // EJSONPARSE. Keep caller-provided diagnostics authoritative.
                if explicit.is_none() && error.json_position.is_some() {
                    let real = node.target.as_deref().unwrap_or(location);
                    let dir = display_location(self.base, real);
                    let path = display(&Path::new(&dir).join("package.json"));
                    return diagnostic(error.code, Some(&path));
                }
                diagnostic(error.code, explicit.map(String::as_str))
            });
            out["errors"] = Value::Array(errors.collect());
        }
        if let Some(context) = &node.override_context {
            out["overrides"] = json!({});
            for (key, value) in context.entries() {
                out["overrides"][key] = value.into();
            }
        }
    }

    fn visit(&self, loc: &str, seen: &mut HashSet<String>, compact: bool) -> Value {
        let Some(node) = self.tree.inventory.get(loc) else {
            return Value::Null;
        };
        if !seen.insert(loc.into()) {
            return json!({"location":loc});
        }
        let fallback;
        let name = if node.name.is_empty() {
            fallback = crate::node::detached::folder_name(self.base);
            fallback.as_deref().unwrap_or("")
        } else {
            &node.name
        };
        let mut out = json!({"name":name});
        let target = node.target.as_deref();
        // Link keeps its original packageName when the target manifest
        // changes. Only the version getter reads the new target.
        if let Some(package_name) = node
            .manifest_name_value()
            .filter(|value| crate::node::truthy(value) && value.as_str() != Some(name))
        {
            out["packageName"] = package_name.clone();
        }
        let source = target.and_then(|path| self.tree.inventory.get(path));
        let version = &source.unwrap_or(node).package["version"];
        if crate::node::truthy(version) {
            out["version"] = version.clone();
        }
        out["location"] = loc.into();
        let node_path = display_location(self.base, loc);
        let link = target.map(|path| {
            // Link.resolved is relative to the directory containing the link.
            // For the root link that directory is above the project base.
            let realpath = display_location(self.base, path);
            let link_path = Path::new(&node_path);
            let parent = link_path.parent().unwrap_or(link_path);
            let rel = crate::relpath::relpath(parent, Path::new(&realpath));
            (realpath, rel)
        });
        out["path"] = node_path.into();
        if let Some((realpath, rel)) = link {
            out["realpath"] = realpath.into();
            out["resolved"] = format!("file:{rel}").into();
        } else if self.tree.inventory.uses_virtual_metadata() {
            // #loadNode resolves against the lock directory, which can
            // differ from the display base supplied to Printable.
            let root = self.tree.inventory.known_root_path().unwrap_or(self.base);
            if let Some(resolved) = node.virtual_resolution(root) {
                out["resolved"] = resolved.into();
            }
        } else if let Some(resolved) = node.resolved_from(self.base) {
            out["resolved"] = resolved.into();
        }
        self.details(node, &mut out);
        self.edges(node, &mut out, compact);
        if let Some(path) = target {
            out["target"] = self.visit(path, seen, compact);
        } else if let Some(group) = self.children.get(loc) {
            if !group.folders.is_empty() {
                let folders = group
                    .folders
                    .iter()
                    .map(|child| self.visit(&child.location, seen, compact));
                out["fsChildren"] = Value::Array(folders.collect());
            }
            for child in &group.packages {
                out["children"][&child.name] = self.visit(&child.location, seen, compact);
            }
        }
        out
    }
}

impl fmt::Debug for Printable<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let output = self.visit("", &mut HashSet::new(), true);
        write!(f, "{output:#}")
    }
}

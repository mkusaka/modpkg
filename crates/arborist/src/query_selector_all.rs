//! Local dependency selectors from lib/query-selector-all.js.
mod advisories;
mod attribute;
mod parser;
use crate::{EdgeType, Error, Flags, Node, Tree};
use modpkg_npm_package_arg::resolve;
use parser::{compound, split, steps, Predicate};
use serde_json::{json, Value};
use std::{
    borrow::Cow,
    collections::{BTreeSet, HashMap},
    path::{Component, Path, PathBuf},
};
type Set = BTreeSet<usize>;

// missingPseudo constructs entries with the current target's constructor.
// A nested :is or :not targets a selector, so these entries can make a
// condition true but cannot be projected as installed packages.
#[derive(Default)]
struct Selection {
    nodes: Set,
    // Each nested :missing constructs fresh objects. Track generation rather
    // than cloning the graph so :not can subtract by identity.
    targetless: Set,
}

impl Selection {
    fn is_empty(&self) -> bool {
        self.targetless.is_empty() && self.nodes.is_empty()
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Scope {
    Node(usize),
    Selector,
    Placeholder,
}

fn undefined_property(key: &str) -> Error {
    Error::new(
        "EQUERYTARGET",
        format!("Cannot read properties of undefined (reading '{key}')"),
    )
}

pub struct QueryItem<'a> {
    pub node: Cow<'a, Node>,
    pub flags: Flags,
    pub missing: bool,
    pub overridden: bool,
    pub advisories: Option<Value>,
    /// The CLI reports the physical target's inBundle flag.
    pub bundled: bool,
    // The selector itself tests the logical node, which may be a link.
    logical_bundle: bool,
}

struct Query<'a> {
    tree: &'a Tree,
    warn: &'a (dyn Fn(&str) + Sync),
    items: Vec<QueryItem<'a>>,
    children: Vec<Set>,
    parents: Vec<Set>,
    root: usize,
    project_folder: Option<String>,
    project: Option<PathBuf>,
    workspace: Set,
}

impl Tree {
    pub fn query_selector_all(
        &self,
        selector: &str,
        scope: &str,
    ) -> Result<Vec<QueryItem<'_>>, Error> {
        self.query_with_outdated(selector, scope, |_, _| {
            Err(Error::new("EQUERYNOPSEUDO", ":outdated"))
        })
    }

    /// Defer registry I/O until a selector actually reaches a public package.
    pub fn query_with_outdated(
        &self,
        selector: &str,
        scope: &str,
        outdated: impl FnMut(&Node, &str) -> Result<bool, Error>,
    ) -> Result<Vec<QueryItem<'_>>, Error> {
        self.query_with_providers(selector, scope, outdated, |_| {
            Err(Error::new("EQUERYNOPSEUDO", ":vuln"))
        })
    }

    /// Fetch bulk advisories only for the first nonempty :vuln selection.
    /// Nested selectors share the response for this query.
    pub fn query_with_providers(
        &self,
        selector: &str,
        scope: &str,
        outdated: impl FnMut(&Node, &str) -> Result<bool, Error>,
        fetch: impl FnMut(&Value) -> Result<Value, Error>,
    ) -> Result<Vec<QueryItem<'_>>, Error> {
        self.query_with_providers_at(
            selector,
            scope,
            None,
            |node| Ok(Cow::Borrowed(&node.package)),
            outdated,
            fetch,
        )
    }

    /// npm idType matches both the install name and the package name.
    /// The root has no inventory path, so only a caller with the project
    /// directory can supply its folder name. Preserve its manifest as-is.
    /// Attribute predicates read the same package projection as the caller
    /// displays. Resolving dependencies still uses the original inventory.
    pub fn query_with_providers_at(
        &self,
        selector: &str,
        scope: &str,
        project: Option<&Path>,
        manifest: impl Fn(&Node) -> Result<Cow<'_, Value>, Error>,
        outdated: impl FnMut(&Node, &str) -> Result<bool, Error>,
        fetch: impl FnMut(&Value) -> Result<Value, Error>,
    ) -> Result<Vec<QueryItem<'_>>, Error> {
        if selector.trim().is_empty() {
            return Ok(vec![]);
        }
        self.query_view(false)?
            .query_with_providers_at(selector, scope, project, manifest, outdated, fetch)
    }

    /// Share immutable flags and bundle membership across workspace queries.
    /// Only virtual inspection can rely on flags recorded in the lockfile.
    pub fn query_view(&self, virtual_tree: bool) -> Result<QueryView<'_>, Error> {
        let flags = if virtual_tree {
            self.virtual_flags()?
        } else {
            self.calc_dep_flags(Flags::default())
        };
        Ok(QueryView {
            tree: self,
            warn: &|_| {},
            flags,
            bundled: self.bundled_locations(),
        })
    }
}

pub struct QueryView<'a> {
    tree: &'a Tree,
    warn: &'a (dyn Fn(&str) + Sync),
    flags: indexmap::IndexMap<&'a str, Flags>,
    bundled: std::collections::HashSet<&'a str>,
}

impl<'a> QueryView<'a> {
    /// Send warnings at evaluation time, including nested selector calls.
    pub fn with_warnings(mut self, warn: &'a (dyn Fn(&str) + Sync)) -> Self {
        self.warn = warn;
        self
    }

    pub fn query_with_providers_at(
        &self,
        selector: &str,
        scope: &str,
        project: Option<&Path>,
        manifest: impl Fn(&Node) -> Result<Cow<'_, Value>, Error>,
        mut outdated: impl FnMut(&Node, &str) -> Result<bool, Error>,
        mut fetch: impl FnMut(&Value) -> Result<Value, Error>,
    ) -> Result<Vec<QueryItem<'a>>, Error> {
        if selector.trim().is_empty() {
            return Ok(vec![]);
        }
        let tree = self.tree;
        let flags = &self.flags;
        let bundled = &self.bundled;
        let mut index = HashMap::new();
        let mut items = Vec::new();
        for (loc, node) in tree.inventory.iter() {
            index.insert(loc, items.len());
            items.push(QueryItem {
                node: Cow::Borrowed(node),
                flags: flags[loc],
                missing: false,
                bundled: bundled.contains(node.target.as_deref().unwrap_or(loc)),
                advisories: None,
                logical_bundle: bundled.contains(loc),
                overridden: tree.overridden(node),
            });
        }
        let mut children = vec![Set::new(); items.len()];
        let mut parents = children.clone();
        let mut workspace = Set::new();
        for (loc, node) in tree.inventory.iter() {
            let from = index[loc];
            for edge in node.edges_out.values() {
                let to = if let Some(target) = &edge.to {
                    let logical = index[target.as_str()];
                    // Store-to-store links describe physical wiring only.
                    // Traverse to their canonical dependency, keeping links
                    // outside the store visible as logical package entries.
                    if target.starts_with("node_modules/.store/") {
                        items[logical]
                            .node
                            .target
                            .as_deref()
                            .filter(|path| path.starts_with("node_modules/.store/"))
                            .and_then(|path| index.get(path).copied())
                            .unwrap_or(logical)
                    } else {
                        logical
                    }
                } else if edge.missing() {
                    let version = project.map_or(Cow::Borrowed(edge.spec.as_str()), |base| {
                        edge.display_spec(base)
                    });
                    let mut missing = Node::new("", json!({"name":edge.name,"version":version}))?;
                    missing
                        .edges_in
                        .push((edge.from.clone(), edge.name.clone()));
                    items.push(QueryItem {
                        node: Cow::Owned(missing),
                        // missingPseudo constructs detached Nodes whose
                        // dependency flags have not been recalculated.
                        flags: Flags::RESET,
                        missing: true,
                        bundled: false,
                        advisories: None,
                        logical_bundle: false,
                        overridden: false,
                    });
                    parents.push(Set::new());
                    children.push(Set::new());
                    items.len() - 1
                } else {
                    continue;
                };
                if edge.kind == EdgeType::Workspace {
                    workspace.insert(to);
                }
                children[from].insert(to);
                parents[to].insert(from);
            }
        }
        for (loc, node) in tree.inventory.iter() {
            if let Some(target) = &node.target {
                let link = index[loc];
                let target = index[target.as_str()];
                // Combinators can follow a link, but npm's edgeIsType and
                // sibling selection only follow actual incoming edges.
                // A dev edge to a workspace link does not become a dev
                // edge to the target or to every dependency of the target.
                children[link] = children[target].clone();
                // A linked store target backs the logical link. Its outgoing
                // edges are visible through the link, but the backing node
                // itself is not another direct dependency of the consumer.
                if items[target]
                    .node
                    .in_node_modules()
                    .is_some_and(|slot| slot.starts_with("node_modules/.store/"))
                {
                    continue;
                }
                for &parent in &parents[link] {
                    children[parent].insert(target);
                }
                if workspace.contains(&link) {
                    workspace.insert(target);
                }
            }
        }
        let scope = *index
            .get(scope)
            .ok_or_else(|| Error::new("ENOENT", scope))?;
        // Synthetic missing nodes are not members of the initial inventory.
        let all = Selection {
            nodes: (0..index.len()).collect(),
            targetless: Set::new(),
        };
        let q = Query {
            tree,
            warn: self.warn,
            items,
            children,
            parents,
            root: index[""],
            project: project.map(Path::to_owned),
            project_folder: project.and_then(crate::node::detached::folder_name),
            workspace,
        };
        let mut advisories = advisories::Advisories {
            fetch: &mut fetch,
            cache: None,
            context: Default::default(),
        };
        let selected = q.select(
            selector,
            &all,
            Scope::Node(scope),
            &manifest,
            &mut outdated,
            &mut advisories,
        )?;
        if !selected.targetless.is_empty() {
            return Err(Error::new(
                "EQUERYTARGET",
                "Cannot destructure property 'location' of 'node.target' as it is undefined.",
            ));
        }
        let mut result: Vec<_> = q
            .items
            .into_iter()
            .enumerate()
            .filter_map(|(i, mut item)| {
                if !selected.nodes.contains(&i) {
                    return None;
                }
                item.advisories = advisories.context.remove(&i);
                Some(item)
            })
            .collect();
        result
            .sort_by(|a, b| crate::printable::compare_english(&a.node.location, &b.node.location));
        Ok(result)
    }
}

impl Query<'_> {
    fn expand(&self, relation: char, input: &Set) -> Set {
        match relation {
            '>' => input
                .iter()
                .flat_map(|i| self.children[*i].iter().copied())
                .collect(),
            '~' => input
                .iter()
                .flat_map(|i| &self.parents[*i])
                .flat_map(|p| &self.children[*p])
                .filter(|i| !input.contains(i))
                .copied()
                .collect(),
            ' ' => {
                let mut result = Set::new();
                let mut stack: Vec<_> = input.iter().copied().collect();
                while let Some(i) = stack.pop() {
                    for &child in &self.children[i] {
                        if result.insert(child) {
                            stack.push(child);
                        }
                    }
                }
                result
            }
            _ => input.clone(),
        }
    }

    fn select(
        &self,
        selector: &str,
        initial: &Selection,
        scope: Scope,
        manifest: &impl Fn(&Node) -> Result<Cow<'_, Value>, Error>,
        outdated: &mut impl FnMut(&Node, &str) -> Result<bool, Error>,
        advisories: &mut advisories::Advisories<'_>,
    ) -> Result<Selection, Error> {
        let mut result = Selection::default();
        for branch in split(selector)? {
            let mut current = initial.nodes.clone();
            let mut targetless = initial.targetless.clone();
            for (op, step) in steps(branch)? {
                current = self.expand(op, &current);
                if op != '=' {
                    targetless.clear();
                }
                let filters = compound(step)?;
                if op != '=' && filters.first() != Some(&":missing") {
                    current.retain(|i| !self.items[*i].missing);
                }
                for (position, token) in filters.into_iter().enumerate() {
                    if token == ":missing" {
                        // npm scans all missing edges, then applies a pending
                        // combinator if this is its first right-hand token.
                        // Inside :has, missingPseudo constructs a detached node
                        // using the candidate's constructor. A Link requires a
                        // realpath even when the combinator would reject the edge.
                        if self.items.len() > self.tree.inventory.nodes.len()
                            && matches!(scope, Scope::Node(i) if self.items[i].node.target.is_some())
                        {
                            return Err(Error::new(
                                "EQUERYTARGET",
                                "must provide realpath for Link node",
                            ));
                        }
                        if position == 0 && op != '=' {
                            current.retain(|i| self.items[*i].missing);
                        } else {
                            current = (self.tree.inventory.nodes.len()..self.items.len()).collect();
                        }
                        targetless.clear();
                        if !matches!(scope, Scope::Node(_)) && !current.is_empty() {
                            targetless
                                .insert(initial.targetless.last().copied().unwrap_or_default() + 1);
                            current.clear();
                        }
                        continue;
                    }
                    let (key, args) = token
                        .split_once('(')
                        .map_or((token, ""), |(k, v)| (k, v.strip_suffix(')').unwrap_or(v)));
                    if matches!(key, ":not" | ":is") {
                        // :is and :not evaluate against the pseudo AST node,
                        // which has neither a package scope nor a package root.
                        let input = Selection {
                            nodes: current,
                            targetless,
                        };
                        let inner = self.select(
                            args,
                            &input,
                            Scope::Selector,
                            manifest,
                            outdated,
                            advisories,
                        )?;
                        if key == ":is" {
                            // A nested combinator can select nodes outside the input.
                            current = inner.nodes;
                            targetless = inner.targetless;
                        } else {
                            targetless = input.targetless;
                            targetless.retain(|id| !inner.targetless.contains(id));
                            current = input.nodes;
                            current.retain(|i| !inner.nodes.contains(i));
                        }
                        continue;
                    }
                    if key == ":vuln" {
                        advisories.filter(self, &mut current, args)?;
                        continue;
                    }
                    if key == ":path" {
                        // fixupPaths stringifies only the first selector.
                        let args = split(args)?[0];
                        if !args.is_empty() {
                            if !targetless.is_empty() {
                                return Err(undefined_property("replace"));
                            }
                            // fixupPaths stringifies the selector, preserving
                            // literal quotes and only unescaping slash tokens.
                            let value = args.replace("\\/", "/");
                            let path_value = resolve_location(self.project.as_deref(), &value);
                            // Keep ordinary in-project matches on inventory
                            // keys, without allocating an absolute path per node.
                            let relative = self.project.as_deref().and_then(|root| {
                                Path::new(&path_value).strip_prefix(root).ok()?.to_str()
                            });
                            let absolute = self.project.as_deref().filter(|_| relative.is_none());
                            let path_value = relative.unwrap_or(&path_value);
                            let pattern = modpkg_map_workspaces::PathPattern::new(path_value)
                                .map_err(|e| Error::new("EQUERYNOSELECTOR", e.message))?;
                            current.retain(|i| {
                                let n = &self.items[*i].node;
                                let path = n.target.as_deref().unwrap_or(&n.location);
                                if let Some(project) = absolute {
                                    pattern.is_match(&resolve_location(Some(project), path))
                                } else if path.is_empty() {
                                    path_value.is_empty()
                                } else {
                                    pattern.is_match(path)
                                }
                            });
                        }
                        continue;
                    }
                    if key == ":semver" && args.trim().is_empty() {
                        (self.warn)("usage of :semver() with no parameters is deprecated");
                        continue;
                    }
                    let predicate = Predicate::parse(key, args)?;
                    if !targetless.is_empty() {
                        let keep = match &predicate {
                            Predicate::Any | Predicate::Prod => true,
                            Predicate::Scope => scope == Scope::Placeholder,
                            Predicate::Has => {
                                let input = Selection {
                                    nodes: Set::new(),
                                    targetless: targetless.clone(),
                                };
                                !self
                                    .select(
                                        args,
                                        &input,
                                        Scope::Placeholder,
                                        manifest,
                                        outdated,
                                        advisories,
                                    )?
                                    .is_empty()
                            }
                            Predicate::Id(_) => return Err(undefined_property("name")),
                            Predicate::Private => return Err(undefined_property("private")),
                            Predicate::Empty => return Err(undefined_property("size")),
                            Predicate::Deduped => return Err(undefined_property("edgesIn")),
                            Predicate::Semver(_) => return Err(undefined_property("version")),
                            Predicate::Attr => {
                                let key = token
                                    .trim_start_matches('[')
                                    .split([']', '=', '~', '^', '$', '*', '|'])
                                    .next()
                                    .unwrap_or_default()
                                    .trim();
                                return Err(undefined_property(key));
                            }
                            _ => false,
                        };
                        if !keep {
                            targetless.clear();
                        }
                    }
                    let mut filtered = Set::new();
                    for i in current {
                        let item = &self.items[i];
                        let n = &item.node;
                        let package = || {
                            let target = n
                                .target
                                .as_deref()
                                .and_then(|loc| self.tree.inventory.get(loc))
                                .unwrap_or(n.as_ref());
                            manifest(target)
                        };
                        let matched = match &predicate {
                            Predicate::Any => true,
                            Predicate::Root => {
                                if let Scope::Node(target) = scope {
                                    i == if self.items[target].missing {
                                        target
                                    } else {
                                        self.root
                                    }
                                } else {
                                    false
                                }
                            }
                            Predicate::Scope => Scope::Node(i) == scope,
                            Predicate::Empty => n.edges_out.is_empty(),
                            Predicate::Outdated => {
                                i != self.root
                                    && !attribute::truthy(&n.package["private"])
                                    && outdated(n, args)?
                            }
                            Predicate::Private => attribute::truthy(&n.package["private"]),
                            Predicate::Extraneous => item.flags.extraneous,
                            Predicate::Link => {
                                n.target.is_some() || n.is_top() && i != self.root && !item.missing
                            }
                            Predicate::Deduped => {
                                let target = n
                                    .target
                                    .as_deref()
                                    .and_then(|loc| self.tree.inventory.get(loc))
                                    .unwrap_or(n.as_ref());
                                target.edges_in.len() > 1
                            }
                            Predicate::Overridden => item.overridden,
                            Predicate::Has => {
                                let initial = Selection {
                                    nodes: Set::from([i]),
                                    targetless: Set::new(),
                                };
                                let inner = self.select(
                                    args,
                                    &initial,
                                    Scope::Node(i),
                                    manifest,
                                    outdated,
                                    advisories,
                                )?;
                                !inner.is_empty()
                            }
                            Predicate::Invalid => n.edges_in.iter().any(|(from, name)| {
                                let edge = &self.tree.inventory.nodes[from].edges_out[name];
                                self.tree.edge_error(edge) == Some("INVALID")
                                    && !self
                                        .project
                                        .as_deref()
                                        .is_some_and(|root| n.inspection_root_tarball(root, edge))
                            }),
                            Predicate::Workspace => self.workspace.contains(&i),
                            Predicate::Bundled => item.logical_bundle,
                            Predicate::Prod => !item.flags.dev,
                            Predicate::EdgeType => self.edge_type(i, key),
                            Predicate::Semver(filter) => {
                                if filter.matcher == "[version]" {
                                    filter.test(&n.package)?
                                } else {
                                    filter.test(package()?.as_ref())?
                                }
                            }
                            Predicate::Attr => {
                                !attribute::attributes(package()?.as_ref(), token)?.is_empty()
                            }
                            Predicate::Type(_) | Predicate::Registry | Predicate::UnknownType => {
                                // typePseudo parses every incoming request, including
                                // those following a successful match and unknown types.
                                let mut found = false;
                                for (from, name) in &n.edges_in {
                                    let edge = &self.tree.inventory.nodes[from].edges_out[name];
                                    let spec = resolve(Some(name), &edge.spec, Path::new("."))
                                        .map_err(|e| Error::new(e.code, e.message))?;
                                    found |= match &predicate {
                                        Predicate::Type(kind) => spec.kind == *kind,
                                        Predicate::Registry => spec.registry == Some(true),
                                        _ => false,
                                    };
                                }
                                found
                            }
                            Predicate::Id(id) => {
                                n.name == *id
                                    || n.package_name() == id
                                    || (i == self.root
                                        && self.project_folder.as_deref() == Some(id.as_str()))
                            }
                        };
                        if matched {
                            filtered.insert(i);
                        }
                    }
                    current = filtered;
                }
            }
            result.nodes.extend(current);
            result.targetless.extend(targetless);
        }
        Ok(result)
    }

    fn edge_type(&self, start: usize, key: &str) -> bool {
        let mut seen = Set::new();
        let mut stack = vec![start];
        while let Some(i) = stack.pop() {
            if !seen.insert(i) {
                continue;
            }
            let item = &self.items[i];
            let flag = match key {
                ".peer" => item.flags.peer,
                ".dev" => item.flags.dev,
                _ => item.flags.optional,
            };
            if flag
                || item.node.edges_in.iter().any(|(from, name)| {
                    let e = &self.tree.inventory.nodes[from].edges_out[name];
                    // edgeIsType compares edge.type, not the broader
                    // optional/peer accessors. peerOptional is a distinct
                    // declaration when the node also has a production path.
                    match key {
                        ".peer" => e.kind == EdgeType::Peer,
                        ".dev" => e.kind == EdgeType::Dev,
                        _ => e.kind == EdgeType::Optional,
                    }
                })
            {
                return true;
            }
            stack.extend(&self.parents[i]);
        }
        false
    }
}

// Paths in the inventory use forward slashes on every platform. Resolve
// dot segments relative to the project before applying the glob, just as
// npm resolves the selector against root.realpath before minimatch.
fn resolve_location(project: Option<&Path>, value: &str) -> String {
    if let Some(project) = project {
        // Both operands are lexical. A lockfile target or selector may
        // name a non-existent path and must never cause a filesystem read.
        let mut resolved = PathBuf::new();
        for part in project.join(value).components() {
            match part {
                Component::CurDir => {}
                Component::ParentDir => {
                    resolved.pop();
                }
                part => resolved.push(part),
            }
        }
        return resolved.to_string_lossy().replace('\\', "/");
    }
    if value.starts_with('/') {
        return value.to_owned();
    }
    let mut parts: Vec<&str> = Vec::new();
    for part in value.split('/') {
        match part {
            "" | "." => {}
            ".." if parts.last().is_some_and(|p| *p != "..") => {
                parts.pop();
            }
            _ => parts.push(part),
        }
    }
    parts.join("/")
}

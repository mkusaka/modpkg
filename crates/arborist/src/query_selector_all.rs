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
    collections::{BTreeMap, BTreeSet, HashMap},
    path::{Component, Path, PathBuf},
};
type Set = BTreeSet<usize>;

// missingPseudo constructs entries with the current target's constructor.
// A nested :is or :not targets a selector, so these entries can make a
// condition true but cannot be projected as installed packages.
#[derive(Default)]
struct Selection {
    nodes: Set,
    // Separate selector branches allocate distinct missing nodes, even
    // when they describe the very same unresolved dependency.
    missing_order: Vec<usize>,
    // Each nested :missing constructs fresh objects. Track generation rather
    // than cloning the graph so :not can subtract by identity.
    targetless: Set,
    // typePseudo returns edge.to. All matched missing requests point
    // at the same null value, distinct from synthetic missing nodes.
    null: bool,
}

impl Selection {
    fn is_empty(&self) -> bool {
        !self.null && self.targetless.is_empty() && self.nodes.is_empty()
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Scope {
    Node(usize),
    Selector,
    Placeholder,
    Null,
}

fn null_property(key: &str) -> Error {
    Error::new(
        "EQUERYTARGET",
        format!("Cannot read properties of null (reading '{key}')"),
    )
}

fn undefined_property(key: &str) -> Error {
    Error::new(
        "EQUERYTARGET",
        format!("Cannot read properties of undefined (reading '{key}')"),
    )
}

#[derive(Clone)]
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
    logical_top: bool,
}

impl QueryItem<'_> {
    // missingPseudo assigns the original request to the detached Node.
    // Installed nodes only see edges still connected to their location.
    fn requests<'a>(&'a self, tree: &'a Tree) -> impl Iterator<Item = &'a crate::Edge> {
        let missing = self
            .node
            .edges_in
            .first()
            .filter(|_| self.missing)
            .and_then(|(from, name)| tree.inventory.get(from)?.edges_out.get(name));
        tree.live_incoming(&self.node)
            .map(|(_, edge)| edge)
            .chain(missing)
    }

    fn sort_location(&self) -> &str {
        if self.missing {
            "undefined"
        } else {
            &self.node.location
        }
    }
}

struct Query<'a> {
    tree: &'a Tree,
    warn: &'a (dyn Fn(&str) + Sync),
    items: Vec<QueryItem<'a>>,
    inventory_len: usize,
    children: Vec<Set>,
    parents: Vec<Set>,
    fs_children: HashMap<usize, Vec<usize>>,
    root: usize,
    project_folder: Option<String>,
    project: Option<PathBuf>,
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
            |node| Ok(node.query_manifest(self.inventory.virtual_inspection)),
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
        let virtual_tree = self.inventory.uses_virtual_metadata();
        self.query_view(virtual_tree)?
            .query_with_providers_at(selector, scope, project, manifest, outdated, fetch)
    }

    /// Share immutable flags and bundle membership across workspace queries.
    /// An actual scan that accepted a hidden cache inherits its hydrated
    /// flags. Force scans and install trees always use fresh reachability.
    pub fn query_view(&self, virtual_tree: bool) -> Result<QueryView<'_>, Error> {
        let hidden = self.inventory.scanned_packages && self.supplied_virtual_root;
        let flags = if virtual_tree || hidden {
            self.virtual_flags()?
        } else {
            self.calc_dep_flags(Flags::default())
        };
        let lookup_parents = if virtual_tree {
            BTreeMap::new()
        } else {
            self.lookup_parent_flags(|loc| flags.get(loc).is_some_and(|f| !f.extraneous))
        };
        Ok(QueryView {
            lookup_parents,
            global_prefix: None,
            virtual_tree,
            tree: self,
            warn: &|_| {},
            flags,
            bundled: self.inspected_bundle_members(),
        })
    }

    // load-actual.js #findMissingEdges creates dummy parents when
    // resolving a sibling under a workspace or physical store. Keep
    // them out of the install inventory and never read their manifests.
    pub(crate) fn lookup_parent_flags(
        &self,
        required: impl Fn(&str) -> bool,
    ) -> BTreeMap<&str, bool> {
        let mut lookup_parents = BTreeMap::new();
        for (_, node) in self.inventory.iter() {
            let Some(slot) = node.in_node_modules() else {
                continue;
            };
            if self.live_incoming(node).next().is_some()
                && !self.inventory.nodes.contains_key(slot)
                && (self.inventory.display_ancestors || node.sibling_slot() == Some(slot))
            {
                lookup_parents.insert(slot, true);
            }
        }
        if !lookup_parents.is_empty() {
            // calc-dep-flags.js clears extraneous on all resolveParents
            // of a required node, including these otherwise empty slots.
            for (path, _) in self.inventory.iter() {
                if required(path) {
                    for (end, _) in path.match_indices('/') {
                        if let Some(flag) = lookup_parents.get_mut(&path[..end]) {
                            *flag = false;
                        }
                    }
                }
            }
        }
        lookup_parents
    }
}

pub struct QueryView<'a> {
    global_prefix: Option<&'a Path>,
    lookup_parents: BTreeMap<&'a str, bool>,
    virtual_tree: bool,
    tree: &'a Tree,
    warn: &'a (dyn Fn(&str) + Sync),
    flags: indexmap::IndexMap<&'a str, Flags>,
    bundled: std::collections::HashSet<&'a str>,
}

impl<'a> QueryView<'a> {
    /// Global packages immediately below the project root are top nodes.
    /// Keep the logical prefix as well as the real path used by :path.
    pub fn with_global_prefix(mut self, prefix: &'a Path) -> Self {
        self.global_prefix = Some(prefix);
        self
    }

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
        let global = tree.inventory.global_root.is_some() || self.global_prefix.is_some();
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
                // Node.isTop depends on an actual parent, not the presence
                // of a node_modules component anywhere in the path.
                logical_top: node.in_node_modules().is_none_or(|parent| {
                    global && parent.is_empty()
                        || !tree.inventory.nodes.contains_key(parent)
                            && !self.lookup_parents.contains_key(parent)
                }),
                overridden: tree.overridden(node),
            });
        }
        let installed = items.len();
        for (&slot, &extraneous) in &self.lookup_parents {
            index.insert(slot, items.len());
            let mut node = Node::new(slot, json!({}))?;
            let logical_top = node
                .in_node_modules()
                .is_none_or(|parent| !tree.inventory.nodes.contains_key(parent));
            node.manifest_name = crate::node::ManifestName::Absent;
            node.package = json!({});
            items.push(QueryItem {
                node: Cow::Owned(node),
                flags: Flags {
                    extraneous,
                    ..Flags::default()
                },
                missing: false,
                bundled: false,
                advisories: None,
                logical_bundle: false,
                logical_top,
                overridden: false,
            });
        }
        // loadActual keeps a global root Link and its target in inventory
        // when the prefix is an alias. Only the Link is :root and :scope.
        // It has no outgoing edges itself, but combinators use its target.
        let mut root = index[""];
        let alias = self
            .global_prefix
            .zip(project)
            .filter(|(prefix, real)| !self.virtual_tree && prefix != real)
            .map(|(prefix, real)| crate::relpath::relpath(real, prefix))
            .filter(|location| !location.is_empty());
        if let Some(location) = alias {
            let mut link = Node::new("", json!({}))?;
            link.location = location;
            link.target = Some(String::new());
            link.name = items[root].node.name.clone();
            let flags = items[root].flags;
            root = items.len();
            items.push(QueryItem {
                node: Cow::Owned(link),
                flags,
                missing: false,
                bundled: false,
                advisories: None,
                logical_bundle: false,
                logical_top: true,
                overridden: false,
            });
        }
        let inventory_len = items.len();
        let mut children = vec![Set::new(); inventory_len];
        let mut parents = children.clone();
        for (loc, node) in tree.inventory.iter() {
            let from = index[loc];
            for edge in node.edges_out.values() {
                let target = edge
                    .to
                    .as_deref()
                    .and_then(|loc| index.get(loc))
                    .copied()
                    .filter(|&i| i < installed);
                let to = if let Some(target) = target {
                    // Direct edges always point at their logical entry.
                    // Store links and physical targets compete only after
                    // the full selector has run, in Query's CLI projection.
                    target
                } else if !edge.optional() {
                    let version = project.map_or(Cow::Borrowed(edge.spec.as_str()), |base| {
                        edge.display_spec(base)
                    });
                    let mut missing = Node::new("", json!({"name":edge.name,"version":version}))?;
                    // missingPseudo uses a detached Node. syncNormalize
                    // derives its ID from the request, not a resolved pin.
                    crate::node::inspect_id(&mut missing.package, false)?;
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
                        logical_top: false,
                        overridden: false,
                    });
                    parents.push(Set::new());
                    children.push(Set::new());
                    items.len() - 1
                } else {
                    continue;
                };
                children[from].insert(to);
                parents[to].insert(from);
            }
        }
        let fs_parent = |loc: &str| {
            if !self.lookup_parents.is_empty() {
                for (end, _) in loc.rmatch_indices('/') {
                    if let Some(&id) = index.get(&loc[..end]) {
                        return Some(id);
                    }
                }
            }
            tree.resolve_parent_of(loc)
                .map(|parent| index[parent.location.as_str()])
        };
        let mut fs_children = HashMap::<usize, Vec<usize>>::new();
        for (loc, node) in tree.inventory.iter() {
            if !loc.is_empty() && items[index[loc]].logical_top {
                if let Some(owner) = fs_parent(loc) {
                    fs_children.entry(owner).or_default().push(index[loc]);
                }
            }
            if let Some(target) = &node.target {
                // A retained alias can outlive a replaced parent of its
                // target. It remains selectable but has no live children.
                let Some(&target) = index.get(target.as_str()) else {
                    continue;
                };
                // hasParent only treats a top-level target as a direct
                // child when its resolving parent owns a physical link.
                // Other consumers of a hoisted link see just the link.
                let actual = &items[target].node;
                // loadActual tests the real path, including store parents
                // above the project or outside the standard slot layout.
                let stored = !self.virtual_tree
                    && !actual.location.is_empty()
                    && (tree.inventory.actual_root_in_store
                        || actual.location.starts_with("node_modules/.store/")
                        || actual.location.contains("/node_modules/.store/"));
                if items[target].logical_top && !stored {
                    let owner = fs_parent(&actual.location);
                    if let Some(parent) = tree
                        .parent_of(loc)
                        .filter(|p| owner == Some(index[p.location.as_str()]))
                    {
                        children[index[parent.location.as_str()]].insert(target);
                    }
                }
            }
        }
        let scope = if scope.is_empty() {
            root
        } else {
            *index
                .get(scope)
                .ok_or_else(|| Error::new("ENOENT", scope))?
        };
        // Synthetic missing nodes are not members of the initial inventory.
        let all = Selection {
            nodes: (0..inventory_len).collect(),
            ..Selection::default()
        };
        let q = Query {
            inventory_len,
            tree,
            warn: self.warn,
            items,
            children,
            parents,
            root,
            project: project.map(Path::to_owned),
            project_folder: project.and_then(crate::node::detached::folder_name),
            fs_children,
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
        if selected.null {
            // Sorting mixed results accesses location before the CLI
            // projects the target of a single result.
            return Err(null_property(if selected.nodes.is_empty() {
                "target"
            } else {
                "location"
            }));
        }
        if !selected.targetless.is_empty() {
            return Err(Error::new(
                "EQUERYTARGET",
                "Cannot destructure property 'location' of 'node.target' as it is undefined.",
            ));
        }
        let mut detached = Vec::with_capacity(selected.missing_order.len());
        for i in selected.missing_order {
            detached.push(q.items[i].clone());
        }
        let mut result: Vec<_> = q
            .items
            .into_iter()
            .enumerate()
            .filter_map(|(i, mut item)| {
                if !selected.nodes.contains(&i) || item.missing && !detached.is_empty() {
                    return None;
                }
                item.advisories = advisories.context.remove(&i);
                Some(item)
            })
            .collect();
        result.extend(detached);
        // Detached nodes have no location. localeCompare coerces it to
        // "undefined", preserving branch order for equal sort keys.
        result.sort_by(|a, b| {
            crate::printable::compare_english(a.sort_location(), b.sort_location())
        });
        Ok(result)
    }
}

impl Query<'_> {
    // Node.isProjectRoot includes the root Link and its physical target,
    // but not a second alias pointing at that same target. Each detached
    // :missing result is itself a project root.
    fn may_query(&self, index: usize) -> bool {
        let item = &self.items[index];
        index != self.root
            && !item.missing
            && self.link_target(self.root) != Some(index)
            && !attribute::truthy(&item.node.package["private"])
    }

    fn link_target(&self, index: usize) -> Option<usize> {
        let location = self.items[index].node.target.as_deref()?;
        self.tree.inventory.nodes.get_index_of(location)
    }

    // hasParent compares against the link target, not a potentially
    // incomplete snapshot of its edges taken while building the graph.
    fn direct_children(&self, index: usize) -> &Set {
        &self.children[self.link_target(index).unwrap_or(index)]
    }

    fn expand(&self, relation: char, input: &Set) -> Set {
        match relation {
            // Arborist implements no adjacent-sibling filter. A token
            // following '+' starts from the complete inventory.
            '+' => (0..self.inventory_len).collect(),
            '>' => input
                .iter()
                .flat_map(|i| self.direct_children(*i).iter().copied())
                .collect(),
            '~' => input
                .iter()
                .flat_map(|i| &self.parents[*i])
                .flat_map(|p| self.direct_children(*p))
                .filter(|i| !input.contains(i))
                .copied()
                .collect(),
            ' ' => {
                // hasAscendant follows resolveParent for top nodes only
                // after matching a logical child. A filesystem relationship
                // alone does not satisfy the initial hasParent check.
                let mut result = Set::new();
                let mut stack: Vec<_> = input
                    .iter()
                    .flat_map(|i| self.direct_children(*i).iter().copied())
                    .collect();
                while let Some(i) = stack.pop() {
                    if !result.insert(i) {
                        continue;
                    }
                    stack.extend(self.link_target(i));
                    stack.extend(self.children[i].iter().copied());
                    if let Some(children) = self.fs_children.get(&i) {
                        stack.extend(children.iter().copied());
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
        let mut branches = split(selector)?;
        if branches.len() > 1 && branches.last() == Some(&"") {
            branches.pop();
        }
        let multiple = branches.len() > 1 && matches!(scope, Scope::Node(_));
        for branch in branches {
            let mut current = initial.nodes.clone();
            let mut targetless = initial.targetless.clone();
            let mut null = initial.null;
            for (op, step) in steps(branch)? {
                if null && op != '=' {
                    match op {
                        '~' => return Err(null_property("edgesIn")),
                        '>' | ' ' => return Err(null_property("isLink")),
                        _ => null = false,
                    }
                }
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
                        if self.items.len() > self.inventory_len
                            && matches!(scope, Scope::Node(i) if self.items[i].node.target.is_some())
                        {
                            return Err(Error::new(
                                "EQUERYTARGET",
                                "must provide realpath for Link node",
                            ));
                        }
                        if position == 0 && matches!(op, '>' | '~' | ' ') {
                            current.retain(|i| self.items[*i].missing);
                        } else {
                            current = (self.inventory_len..self.items.len()).collect();
                        }
                        targetless.clear();
                        null = false;
                        if scope == Scope::Null && !current.is_empty() {
                            return Err(null_property("constructor"));
                        }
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
                    // Bare pseudos have no nested selectors. Empty
                    // parentheses instead supply one empty selector.
                    if token == key {
                        match key {
                            ":type" | ":attr" => return Err(undefined_property("nodes")),
                            ":has" | ":is" => {
                                current.clear();
                                targetless.clear();
                                null = false;
                                continue;
                            }
                            ":not" => continue,
                            _ => {}
                        }
                    }
                    if key == ":attr" && args.trim().is_empty() {
                        return Err(undefined_property("type"));
                    }
                    if matches!(key, ":not" | ":is") {
                        // :is and :not evaluate against the pseudo AST node,
                        // which has neither a package scope nor a package root.
                        let input = Selection {
                            nodes: current,
                            targetless,
                            null,
                            missing_order: Vec::new(),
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
                            null = inner.null;
                        } else {
                            null = input.null && !inner.null;
                            targetless = input.targetless;
                            targetless.retain(|id| !inner.targetless.contains(id));
                            current = input.nodes;
                            current.retain(|i| !inner.nodes.contains(i));
                        }
                        continue;
                    }
                    if key == ":vuln" {
                        if null {
                            return Err(null_property("isProjectRoot"));
                        }
                        advisories.filter(self, &mut current, args)?;
                        continue;
                    }
                    if key == ":path" {
                        // fixupPaths stringifies only the first selector.
                        let args = if token == key {
                            "undefined"
                        } else {
                            split(args)?[0]
                        };
                        if !args.is_empty() {
                            if null {
                                return Err(null_property("realpath"));
                            }
                            if !targetless.is_empty() {
                                return Err(undefined_property("replace"));
                            }
                            // Detached nodes have a null realpath. They
                            // follow the inventory in the index, including
                            // when earlier filters narrowed the selection.
                            if current.last().is_some_and(|i| *i >= self.inventory_len) {
                                return Err(null_property("replace"));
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
                    if key == ":semver" && (args.trim().is_empty() || split(args)?.len() > 3) {
                        (self.warn)("usage of :semver() with no parameters is deprecated");
                        continue;
                    }
                    // fixupOutdated keeps the first nested selector. Only
                    // a bare pseudo has no kind and defaults to "any".
                    let args = if key == ":outdated" {
                        if token == key {
                            "any"
                        } else {
                            split(args)?[0]
                        }
                    } else {
                        args
                    };
                    let predicate = Predicate::parse(key, args, token)?;
                    if null {
                        null = match &predicate {
                            Predicate::Any => true,
                            Predicate::Root if scope == Scope::Null => {
                                return Err(null_property("root"));
                            }
                            Predicate::Root => false,
                            Predicate::Scope => scope == Scope::Null,
                            Predicate::Has => {
                                let input = Selection {
                                    null: true,
                                    ..Selection::default()
                                };
                                !self
                                    .select(
                                        args,
                                        &input,
                                        Scope::Null,
                                        manifest,
                                        outdated,
                                        advisories,
                                    )?
                                    .is_empty()
                            }
                            Predicate::Empty => return Err(null_property("edgesOut")),
                            Predicate::Invalid
                            | Predicate::Registry
                            | Predicate::Type(_)
                            | Predicate::UnknownType => return Err(null_property("edgesIn")),
                            Predicate::Extraneous => return Err(null_property("extraneous")),
                            Predicate::Link => return Err(null_property("isLink")),
                            Predicate::Deduped => return Err(null_property("target")),
                            Predicate::Overridden => return Err(null_property("overridden")),
                            Predicate::Workspace => return Err(null_property("isWorkspace")),
                            Predicate::Bundled => return Err(null_property("inBundle")),
                            Predicate::Prod => return Err(null_property("dev")),
                            Predicate::EdgeType => return Err(null_property(&key[1..])),
                            Predicate::Outdated => return Err(null_property("isProjectRoot")),
                            Predicate::Id(_) => return Err(null_property("name")),
                            _ => return Err(null_property("package")),
                        };
                    }
                    if !targetless.is_empty() {
                        let keep = match &predicate {
                            Predicate::Any | Predicate::Prod => true,
                            Predicate::Scope => scope == Scope::Placeholder,
                            Predicate::Has => {
                                let input = Selection {
                                    targetless: targetless.clone(),
                                    ..Selection::default()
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
                            Predicate::Semver(filter) => {
                                return Err(undefined_property(filter.matcher.first_key()))
                            }
                            Predicate::Attr(matcher) => {
                                return Err(undefined_property(matcher.first_key()))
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
                            if i == self.root && n.target.as_deref() == Some("") {
                                // The root Link has its own empty package. CLI
                                // projection later expands its physical target.
                                return Ok(Cow::Borrowed(&n.package));
                            }
                            // loadVirtual refreshes a link target after
                            // constructing the Link. Attribute predicates
                            // read that Link's own earlier package, even
                            // though the CLI later projects the target.
                            if self.tree.inventory.uses_virtual_metadata() {
                                return manifest(n);
                            }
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
                            Predicate::Outdated => self.may_query(i) && outdated(n, args)?,
                            Predicate::Private => attribute::truthy(&n.package["private"]),
                            Predicate::Extraneous => item.flags.extraneous,
                            Predicate::Link => {
                                n.target.is_some() || item.logical_top && i != self.root
                            }
                            Predicate::Deduped => {
                                let target = match n.target.as_deref() {
                                    None => n.as_ref(),
                                    Some(loc) => self
                                        .tree
                                        .inventory
                                        .get(loc)
                                        .ok_or_else(|| null_property("edgesIn"))?,
                                };
                                self.tree.live_incoming(target).nth(1).is_some()
                            }
                            Predicate::Overridden => item.overridden,
                            Predicate::Has => {
                                let initial = Selection {
                                    nodes: Set::from([i]),
                                    ..Selection::default()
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
                            Predicate::Invalid => item.requests(self.tree).any(|edge| {
                                self.tree.edge_error(edge) == Some("INVALID")
                                    && !self
                                        .project
                                        .as_deref()
                                        .is_some_and(|root| n.inspection_root_tarball(root, edge))
                            }),
                            // A refreshed link and target can have different
                            // package names. A missing node is detached.
                            Predicate::Workspace => self.tree.is_workspace(n),
                            Predicate::Bundled => item.logical_bundle,
                            Predicate::Prod => !item.flags.dev,
                            Predicate::EdgeType => self.edge_type(i, key),
                            Predicate::Semver(filter) => {
                                if filter.version_field {
                                    filter.test(&n.package)?
                                } else {
                                    filter.test(package()?.as_ref())?
                                }
                            }
                            Predicate::Attr(matcher) => matcher.matches(package()?.as_ref())?,
                            Predicate::Type(_) | Predicate::Registry | Predicate::UnknownType => {
                                // typePseudo parses every incoming request, including
                                // those following a successful match and unknown types.
                                let mut found = false;
                                for edge in item.requests(self.tree) {
                                    let name = &edge.name;
                                    let spec = resolve(Some(name), &edge.spec, Path::new("."))
                                        .map_err(|e| Error::new(e.code, e.message))?;
                                    found |= match &predicate {
                                        Predicate::Type(kind) => spec.kind == *kind,
                                        Predicate::Registry => spec.registry == Some(true),
                                        _ => false,
                                    };
                                }
                                if found && item.missing {
                                    null = true;
                                    continue;
                                }
                                found
                            }
                            Predicate::Id(id) => {
                                n.name == *id
                                    || n.package_name() == id
                                    || ((i == self.root || n.location.is_empty() && !item.missing)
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
            if multiple {
                result
                    .missing_order
                    .extend(current.range(self.inventory_len..).copied());
            }
            result.nodes.extend(current);
            result.targetless.extend(targetless);
            result.null |= null;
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
                || item.requests(self.tree).any(|e| {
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

// npm/cli@7acc3775 lib/node.js getBundler and lib/query-selector-all.js
// .bundled. npm 11.21.3 ignores a live inBundle field while following
// a declared bundle through an edge to a hoisted sibling.
#[cfg(test)]
#[test]
fn live_bundle_query_ignores_a_claimed_membership() {
    use crate::Arborist;
    use std::fs;

    for declared in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let mut root = json!({"name":"root","dependencies":{"a":"1"}});
        if declared {
            root["bundleDependencies"] = json!(["a"]);
        }
        let a = json!({
            "name":"a","version":"1.0.0","inBundle":true,"dependencies":{"b":"1"}
        });
        let b = json!({"name":"b","version":"1.0.0","inBundle":false});
        for (path, pkg) in [("", root), ("node_modules/a", a), ("node_modules/b", b)] {
            let dir = tmp.path().join(path);
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("package.json"), pkg.to_string()).unwrap();
        }
        let tree = Arborist::new(tmp.path()).load_actual_force().unwrap();
        let results = tree.query_selector_all(".bundled", "").unwrap();
        let locations: Vec<_> = results.iter().map(|r| r.node.location.as_str()).collect();
        if declared {
            assert_eq!(locations, ["node_modules/a", "node_modules/b"]);
        } else {
            assert!(locations.is_empty());
        }
        let items = tree.query_selector_all("#a, #b", "").unwrap();
        assert_eq!(items.len(), 2);
        assert!(items.iter().all(|item| item.bundled == declared));
        let child = tree.inventory.get("node_modules/a").unwrap();
        assert_eq!(child.package["inBundle"], true);
    }
}

// npm/cli 7acc3775 lib/arborist/load-virtual.js #assignBundles and
// lib/query-selector-all.js .bundled. The raw lock marker is still
// available for install validation, independently of this query view.
#[cfg(test)]
#[test]
fn modern_virtual_bundle_queries_follow_the_actual_declaration() {
    use crate::{Arborist, Shrinkwrap};

    let child = "node_modules/parent/node_modules/a";
    let leaf = "node_modules/parent/node_modules/a/node_modules/leaf";
    for version in [2, 3] {
        for declared in [false, true] {
            let mut parent = json!({"version":"1.0.0","dependencies":{"a":"1"}});
            if declared {
                parent["bundleDependencies"] = json!(["a"]);
            }
            let lock = Shrinkwrap::from_json(json!({
                "lockfileVersion":version,"packages":{
                    "":{"name":"root","dependencies":{"parent":"1"}},
                    "node_modules/parent":parent,
                    (child):{"version":"1.0.0","inBundle":true,"dependencies":{"leaf":"1"}},
                    (leaf):{"version":"1.0.0"}
                }
            }))
            .unwrap();
            let tree = Arborist::new(".").load_inspection_tree(lock, None).unwrap();
            let view = tree.query_view(true).unwrap();
            let results = view
                .query_with_providers_at(
                    ".bundled",
                    "",
                    None,
                    |n| Ok(Cow::Borrowed(&n.package)),
                    |_, _| unreachable!(),
                    |_| unreachable!(),
                )
                .unwrap();
            let locations: Vec<_> = results.iter().map(|r| r.node.location.as_str()).collect();
            if declared {
                assert_eq!(locations, [child, leaf]);
            } else {
                assert!(locations.is_empty());
            }
            assert_eq!(tree.inventory.get(child).unwrap().package["inBundle"], true);
        }
    }
}

// npm/cli 7acc3775 lib/query-selector-all.js hasParent and hasAscendant.
// npm 11.21.3 reaches the nested filesystem top via a matched ancestor
// without treating it as a direct child of the project or the outer link.
#[cfg(test)]
#[test]
fn descendant_queries_follow_nested_filesystem_tops_after_a_logical_edge() {
    use crate::{Arborist, Shrinkwrap};

    let outer = "packages/outer";
    let inner = "packages/outer/inner";
    let lock = Shrinkwrap::from_json(json!({
        "lockfileVersion":3,"packages":{
            "":{"name":"root","dependencies":{"outer":"file:packages/outer"}},
            (outer):{"name":"outer","version":"1.0.0"},
            "node_modules/outer":{"link":true,"resolved":outer},
            (inner):{"name":"inner","version":"1.0.0","dependencies":{"x":"1"}},
            "node_modules/x":{"version":"1.0.0"}
        }
    }))
    .unwrap();
    let tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
    for (selector, count) in [
        (":root > *", 2),
        (":root *", 4),
        ("#outer > *", 0),
        ("#outer *", 0),
        (":root > #inner", 0),
        (":root #inner", 1),
        (":root #x", 1),
    ] {
        let result = tree.query_selector_all(selector, "").unwrap();
        assert_eq!(result.len(), count, "{selector}");
    }
}

// npm/cli 7acc3775 query-selector-all.js linkPseudo and hasAscendant.
// npm 11.21.3 loadVirtual treats an orphaned node_modules entry and a
// plain subdirectory below an installed package as filesystem tops.
#[cfg(test)]
#[test]
fn query_tops_use_installed_parents_instead_of_path_components() {
    use crate::{Arborist, Shrinkwrap};

    for inner in [
        "node_modules/outer/inner",
        "node_modules/outer/missing/node_modules/inner",
    ] {
        let lock = Shrinkwrap::from_json(json!({
            "lockfileVersion":3,"packages":{
                "":{"name":"root","dependencies":{"outer":"1"}},
                "node_modules/outer":{"version":"1.0.0"},
                (inner):{"name":"inner","version":"1.0.0","dependencies":{"x":"1"}},
                "node_modules/x":{"version":"1.0.0"}
            }
        }))
        .unwrap();
        let tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
        let tops = tree.query_selector_all(":link", "").unwrap();
        assert_eq!(tops.len(), 1);
        assert_eq!(tops[0].node.location, inner);
        for (selector, count) in [
            (":root > *", 1),
            (":root *", 3),
            ("#outer *", 0),
            (":root #inner", 1),
            (":root #x", 1),
        ] {
            let result = tree.query_selector_all(selector, "").unwrap();
            assert_eq!(result.len(), count, "{selector}");
        }
    }
}

// npm/cli 7acc3775 load-virtual.js #loadNode does not set the filesystem
// scan's isInStore marker. A virtual store package loses its top status
// only when the lock actually supplies the structural parent.
#[cfg(test)]
#[test]
fn virtual_store_parent_changes_link_and_direct_child_queries() {
    use crate::{Arborist, Shrinkwrap};

    let slot = "node_modules/.store/outer@1";
    let target = "node_modules/.store/outer@1/node_modules/outer";
    let link = "node_modules/outer";
    for present in [false, true] {
        let mut packages = json!({"":{"name":"root","dependencies":{"outer":"1"}}});
        if present {
            packages[slot] = json!({});
        }
        packages[target] = json!({"name":"outer","version":"1.0.0"});
        packages[link] = json!({"link":true,"resolved":target});
        let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":packages}));
        let tree = Arborist::new(".")
            .load_inspection_tree(lock.unwrap(), None)
            .unwrap();
        let view = tree.query_view(true).unwrap();
        for selector in [":link", ":root > *", ":root *"] {
            let result = view
                .query_with_providers_at(
                    selector,
                    "",
                    None,
                    |n| Ok(Cow::Borrowed(&n.package)),
                    |_, _| unreachable!(),
                    |_| unreachable!(),
                )
                .unwrap();
            let matched: BTreeSet<_> = result
                .iter()
                .map(|item| item.node.location.as_str())
                .collect();
            assert!(matched.contains(link));
            assert_eq!(matched.contains(slot), present && selector == ":link");
            assert_eq!(matched.contains(target), !present || selector == ":root *");
        }
    }
}

// npm/cli 7acc3775 query-selector-all.js typePseudo projects edge.to,
// including null. npm 11.21.3 query --package-lock-only distinguishes
// the final target lookup from property access by a subsequent filter.
#[cfg(test)]
#[test]
fn typed_missing_edges_project_a_single_null_result() {
    use crate::{Arborist, Shrinkwrap};

    let lock = Shrinkwrap::from_json(json!({
        "lockfileVersion":3,"packages":{
            "":{"name":"root","dependencies":{"lib":"1","a":"file:local","tag":"latest"}}
        }
    }))
    .unwrap();
    let tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
    for (suffix, property) in [
        (":type(range)", "target"),
        (":type(registry)", "target"),
        (":type(range),:root", "location"),
        (":type(range):empty", "edgesOut"),
        (":type(range):invalid", "edgesIn"),
        (":type(range):not(:root)", "target"),
        (":type(range):has(:scope)", "target"),
    ] {
        let selector = format!(":missing{suffix}");
        let Err(error) = tree.query_selector_all(&selector, "") else {
            panic!("expected a null result for {selector}");
        };
        assert_eq!(error.code, "EQUERYTARGET");
        let expected = format!("Cannot read properties of null (reading '{property}')");
        assert_eq!(error.message, expected, "{selector}");
    }
    for suffix in [":type(git)", ":type(range):root", ":type(range):not(*)"] {
        let selector = format!(":missing{suffix}");
        assert!(tree.query_selector_all(&selector, "").unwrap().is_empty());
    }
    assert_eq!(tree.query_selector_all(":missing", "").unwrap().len(), 3);
}

// npm/cli 7acc3775 load-virtual.js #resolveLinks and query-selector-all.js
// attributeType. npm 11.21.3 tests the original Link snapshot independently
// from a renamed workspace, even though Link.version follows the target.
#[cfg(test)]
#[test]
fn refreshed_workspace_attributes_match_the_links_own_snapshot() {
    use crate::{Arborist, Shrinkwrap};
    use std::fs;

    let tmp = tempfile::tempdir().unwrap();
    let root = json!({"name":"root","workspaces":["packages/*"]});
    let target = "packages/member";
    let link = "node_modules/member";
    let dir = tmp.path().join(target);
    fs::create_dir_all(&dir).unwrap();
    let live = json!({"name":"other","version":"2.0.0","license":"NEW"});
    fs::write(dir.join("package.json"), live.to_string()).unwrap();
    fs::write(tmp.path().join("package.json"), root.to_string()).unwrap();
    let lock = Shrinkwrap::from_json(json!({
        "lockfileVersion":3,"packages":{
            "":root,
            (target):{"name":"member","version":"1.0.0","license":"OLD"},
            (link):{"link":true,"resolved":target}
        }
    }))
    .unwrap();
    let arb = Arborist::new(tmp.path());
    let tree = arb.load_inspection_tree(lock, Some(root)).unwrap();
    for (selector, expected) in [
        ("[license=OLD]", link),
        ("[license=NEW]", target),
        ("[name=member]", link),
        ("[name=other]", target),
        (r#"[version="1.0.0"]"#, link),
        (r#"[version="2.0.0"]"#, target),
        (":semver(1)", link),
        (":semver(2)", target),
    ] {
        let result = tree.query_selector_all(selector, "").unwrap();
        assert_eq!(result.len(), 1, "{selector}");
        assert_eq!(result[0].node.location, expected, "{selector}");
        assert_eq!(result[0].node.version(), "2.0.0");
    }
}

// npm/cli 7acc3775 lib/query-selector-all.js missingPseudo and node.js.
// npm 11.21.3 leaves _id absent for an empty spec only.
#[cfg(test)]
#[test]
fn missing_attributes_include_nonempty_requested_ids() {
    use crate::{Arborist, Shrinkwrap};

    let lock = Shrinkwrap::from_json(json!({
        "lockfileVersion":3,"packages":{
            "":{"name":"app","dependencies":{"a":"^1.0.0","b":"","c":"latest","d":"file:local"}}
        }
    }))
    .unwrap();
    let tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
    assert_eq!(tree.query_selector_all(":missing", "").unwrap().len(), 4);
    let ids = tree.query_selector_all(":missing[_id]", "").unwrap();
    assert_eq!(ids.len(), 3);
    for id in ["a@^1.0.0", "c@latest", "d@file:local"] {
        let selector = format!(":missing[_id='{id}']");
        let hits = tree.query_selector_all(&selector, "").unwrap();
        assert_eq!(hits.len(), 1, "{selector}");
        assert_eq!(hits[0].node.package["_id"], id);
    }
}

// npm/cli 7acc3775 missingPseudo, collect and querySelectorAll sorting.
// Installed nodes share identity across selectors. Each :missing produces
// fresh detached nodes with an undefined location.
#[cfg(test)]
#[test]
fn selector_unions_keep_independent_missing_results_in_branch_order() {
    use crate::{Arborist, Shrinkwrap};

    let lock = Shrinkwrap::from_json(json!({
        "lockfileVersion":3,"packages":{
            "":{"name":"app","dependencies":{"a":"1","b":"2","c":"3"}},
            "node_modules/a":{"version":"1.0.0"},
            "zzz":{"version":"1.0.0"}
        }
    }))
    .unwrap();
    let tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
    let selector = ":missing#c, #a, :missing#b, *, :root > :missing#c";
    let hits = tree.query_selector_all(selector, "").unwrap();
    let names: Vec<_> = hits.iter().map(|item| item.node.name.as_str()).collect();
    assert_eq!(names, ["app", "a", "c", "b", "c", "zzz"]);
    assert_eq!(hits.iter().filter(|item| item.missing).count(), 3);
}

// npm/cli 7acc3775 lib/query-selector-all.js pathPseudo. A missing
// package has no realpath, but :path() skips the path lookup entirely.
#[cfg(test)]
#[test]
fn missing_path_filters_read_null_only_for_selected_items() {
    use crate::{Arborist, Shrinkwrap};

    let lock = Shrinkwrap::from_json(json!({
        "lockfileVersion":3,"packages":{"":{"dependencies":{"missing":"1"}}}
    }))
    .unwrap();
    let tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
    for selector in [
        ":missing:path",
        ":missing:path(.)",
        ":root > :missing:path(*)",
        ":missing:not(:path(*))",
        ":missing:has(:path(*))",
    ] {
        let Err(err) = tree.query_selector_all(selector, "") else {
            panic!("expected null realpath for {selector}");
        };
        assert_eq!(err, null_property("replace"), "{selector}");
    }
    for (selector, count) in [(":missing:path()", 1), (":missing#absent:path(.)", 0)] {
        assert_eq!(tree.query_selector_all(selector, "").unwrap().len(), count);
    }
}

// npm/cli 7acc3775 lib/arborist/load-virtual.js #assignBundles and
// lib/node.js getBundler. npm 11.21.3 includes both nested and hoisted
// children only when the marked package has an active owner declaration.
#[cfg(test)]
#[test]
fn virtual_bundle_queries_use_the_original_header_and_active_edges() {
    use crate::{Arborist, Shrinkwrap};
    use std::fs;

    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let root = json!({"name":"root","dependencies":{"host":"1"}});
    fs::write(dir.join("package.json"), root.to_string()).unwrap();
    let lib = "node_modules/host/node_modules/lib";
    let leaf = "node_modules/host/node_modules/lib/node_modules/leaf";
    let shared = "node_modules/host/node_modules/shared";
    for active in [false, true] {
        let mut deps = json!({});
        if active {
            deps["lib"] = json!("1");
        }
        let children = json!({"leaf":"1","shared":"1"});
        let packages = json!({
            "":root,
            "node_modules/host":{"version":"1.0.0","dependencies":deps},
            (lib):{"version":"1.0.0","inBundle":true,"dependencies":children},
            (leaf):{"version":"1.0.0"},
            (shared):{"version":"1.0.0"}
        });
        let dependencies = json!({"host":{
            "version":"1.0.0","requires":deps,"dependencies":{
                "lib":{"version":"1.0.0","bundled":true,"requires":children,
                    "dependencies":{"leaf":{"version":"1.0.0"}}},
                "shared":{"version":"1.0.0"}
            }
        }});
        for version in [1, 2, 3] {
            for (field, records) in [("packages", &packages), ("dependencies", &dependencies)] {
                let input = json!({"lockfileVersion":version,"requires":true,(field):records});
                fs::write(dir.join("package-lock.json"), input.to_string()).unwrap();
                let lock = Shrinkwrap::load_for_inspection(dir).unwrap();
                let tree = Arborist::new(dir)
                    .load_inspection_tree(lock, Some(root.clone()))
                    .unwrap();
                let hits = tree.query_selector_all(".bundled", "").unwrap();
                let paths: Vec<_> = hits.iter().map(|r| r.node.location.as_str()).collect();
                if active && version == 1 {
                    assert_eq!(paths, [lib, leaf, shared], "{field}");
                } else {
                    assert!(paths.is_empty(), "{field} v{version} active={active}");
                }
                assert_eq!(tree.inventory.get(lib).unwrap().package["inBundle"], true);
            }
        }
    }
}

// npm/cli 7acc3775 lib/node.js getBundler and query-selector-all.js
// .bundled. npm 11.21.3 visits x while checking a's incoming edges in
// the cyclic case, so x cannot subsequently confer membership on z.
#[cfg(test)]
#[test]
fn hoisted_bundle_queries_share_the_owner_cycle_detection() {
    use crate::{Arborist, Shrinkwrap};

    for cycle in [false, true] {
        let mut deps = json!({"z":"1"});
        if cycle {
            deps["a"] = json!("1");
        }
        let lock = Shrinkwrap::from_json(json!({
            "lockfileVersion":3,"requires":true,"packages":{
                "":{"name":"root","dependencies":{"a":"1"}},
                "node_modules/a":{
                    "version":"1.0.0","dependencies":{"x":"1"},"bundleDependencies":["x"]
                },
                "node_modules/a/node_modules/x":{"version":"1.0.0","dependencies":deps},
                "node_modules/a/node_modules/z":{"version":"1.0.0"}
            }
        }))
        .unwrap();
        let tree = Arborist::new(".").load_inspection_tree(lock, None).unwrap();
        let hits = tree.query_selector_all(".bundled", "").unwrap();
        let names: Vec<_> = hits.iter().map(|item| item.node.name.as_str()).collect();
        if cycle {
            assert_eq!(names, ["x"]);
        } else {
            assert_eq!(names, ["x", "z"]);
        }
        let z = tree.query_selector_all("#z", "").unwrap();
        assert_eq!(z[0].bundled, !cycle);
    }
}

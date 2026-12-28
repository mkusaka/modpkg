//! Local dependency selectors from lib/query-selector-all.js.
mod advisories;
mod attribute;
mod parser;
use crate::{EdgeType, Error, Flags, Node, Tree};
use modpkg_npm_package_arg::{resolve, Kind};
use parser::{compound, split, steps, unquote};
use serde_json::{json, Value};
use std::{
    borrow::Cow,
    collections::{BTreeSet, HashMap},
    path::Path,
};
type Set = BTreeSet<usize>;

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
    items: Vec<QueryItem<'a>>,
    children: Vec<Set>,
    parents: Vec<Set>,
    root: usize,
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
        mut outdated: impl FnMut(&Node, &str) -> Result<bool, Error>,
        mut fetch: impl FnMut(&Value) -> Result<Value, Error>,
    ) -> Result<Vec<QueryItem<'_>>, Error> {
        if selector.trim().is_empty() {
            return Ok(vec![]);
        }
        let bundled = self.bundled_locations();
        let flags = self.calc_dep_flags(Flags::default());
        let mut index = HashMap::new();
        let mut items = Vec::new();
        for (loc, node) in self.inventory.iter() {
            index.insert(loc, items.len());
            items.push(QueryItem {
                node: Cow::Borrowed(node),
                flags: flags[loc],
                missing: false,
                bundled: bundled.contains(node.target.as_deref().unwrap_or(loc)),
                advisories: None,
                logical_bundle: bundled.contains(loc),
                overridden: self.overridden(node),
            });
        }
        let mut children = vec![Set::new(); items.len()];
        let mut parents = children.clone();
        let mut workspace = Set::new();
        for (loc, node) in self.inventory.iter() {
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
                    let mut missing = Node::new("", json!({"name":edge.name,"version":edge.spec}))?;
                    missing
                        .edges_in
                        .push((edge.from.clone(), edge.name.clone()));
                    items.push(QueryItem {
                        node: Cow::Owned(missing),
                        flags: Flags::default(),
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
        for (loc, node) in self.inventory.iter() {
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
        let all = (0..items.len()).collect();
        let q = Query {
            tree: self,
            items,
            children,
            parents,
            root: index[""],
            workspace,
        };
        let mut advisories = advisories::Advisories {
            fetch: &mut fetch,
            cache: None,
            context: Default::default(),
        };
        let selected = q.select(selector, &all, scope, &mut outdated, &mut advisories)?;
        let mut result: Vec<_> = q
            .items
            .into_iter()
            .enumerate()
            .filter_map(|(i, mut item)| {
                if !selected.contains(&i) {
                    return None;
                }
                item.advisories = advisories.context.remove(&i);
                Some(item)
            })
            .collect();
        result.sort_by(|a, b| a.node.location.cmp(&b.node.location));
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
        initial: &Set,
        scope: usize,
        outdated: &mut impl FnMut(&Node, &str) -> Result<bool, Error>,
        advisories: &mut advisories::Advisories<'_>,
    ) -> Result<Set, Error> {
        let mut result = Set::new();
        for branch in split(selector)? {
            let mut current = initial.clone();
            for (op, step) in steps(branch)? {
                current = self.expand(op, &current);
                let filters = compound(step)?;
                let missing = filters.contains(&":missing");
                current.retain(|i| self.items[*i].missing == missing);
                for token in filters {
                    let (key, args) = token
                        .split_once('(')
                        .map_or((token, ""), |(k, v)| (k, v.strip_suffix(')').unwrap_or(v)));
                    if matches!(key, ":not" | ":is") {
                        let inner = self.select(args, &current, scope, outdated, advisories)?;
                        if key == ":is" {
                            // A nested combinator can select nodes outside the input.
                            current = inner;
                        } else {
                            current.retain(|i| !inner.contains(i));
                        }
                        continue;
                    }
                    if key == ":vuln" {
                        advisories.filter(self, &mut current, args)?;
                        continue;
                    }
                    if key == ":path" {
                        if !args.is_empty() {
                            let path_value = path_pattern(args);
                            let pattern = globset::GlobBuilder::new(&path_value)
                                .literal_separator(true)
                                .build()
                                .map_err(|e| Error::new("EQUERYNOSELECTOR", e.to_string()))?
                                .compile_matcher();
                            current.retain(|i| {
                                let n = &self.items[*i].node;
                                let path = n.target.as_deref().unwrap_or(&n.location);
                                if path.is_empty() {
                                    path_value.is_empty()
                                } else {
                                    pattern.is_match(path)
                                }
                            });
                        }
                        continue;
                    }
                    let mut filtered = Set::new();
                    for i in current {
                        let item = &self.items[i];
                        let n = &item.node;
                        let matched = match key {
                            "*" | ":missing" => true,
                            ":root" => i == self.root,
                            ":scope" => i == scope,
                            ":empty" => n.edges_out.is_empty(),
                            ":outdated" => {
                                i != self.root && n.package["private"] != true && outdated(n, args)?
                            }
                            ":private" => n.package["private"] == true,
                            ":extraneous" => item.flags.extraneous,
                            ":link" => n.target.is_some() || n.is_top() && i != self.root,
                            ":deduped" => {
                                let target = n
                                    .target
                                    .as_deref()
                                    .and_then(|loc| self.tree.inventory.get(loc))
                                    .unwrap_or(n.as_ref());
                                target.edges_in.len() > 1
                            }
                            ":overridden" => item.overridden,
                            ":has" => {
                                let initial = Set::from([i]);
                                let inner = self.select(args, &initial, i, outdated, advisories)?;
                                !inner.is_empty()
                            }
                            ":invalid" => n.edges_in.iter().any(|(from, name)| {
                                !self
                                    .tree
                                    .edge_valid(&self.tree.inventory.nodes[from].edges_out[name])
                            }),
                            ".workspace" => self.workspace.contains(&i),
                            ".bundled" => item.logical_bundle,
                            ".prod" => !item.flags.dev,
                            ".dev" | ".optional" | ".peer" => self.edge_type(i, key),
                            ":semver" => {
                                args.is_empty() || attribute::semver_test(&n.package, args)?
                            }
                            ":attr" => !attribute::attributes(&n.package, token)?.is_empty(),
                            ":type" => {
                                args.is_empty()
                                    || n.edges_in.iter().any(|(from, name)| {
                                        let edge = &self.tree.inventory.nodes[from].edges_out[name];
                                        resolve(Some(name), &edge.spec, Path::new(".")).is_ok_and(
                                            |spec| match args {
                                                "registry" => spec.registry == Some(true),
                                                "file" => spec.kind == Kind::File,
                                                _ => format!("{:?}", spec.kind)
                                                    .eq_ignore_ascii_case(args),
                                            },
                                        )
                                    })
                            }
                            k if k.starts_with('#') => {
                                let id = unquote(&k[1..]);
                                n.name == id || n.package_name() == id
                            }
                            k if k.starts_with('[') => {
                                !attribute::attributes(&n.package, token)?.is_empty()
                            }
                            k if k.starts_with(':') => return Err(Error::new("EQUERYNOPSEUDO", k)),
                            k if k.starts_with('.') => {
                                return Err(Error::new("EQUERYNODEPTYPE", k))
                            }
                            _ => return Err(Error::new("EQUERYNOSELECTOR", token)),
                        };
                        if matched {
                            filtered.insert(i);
                        }
                    }
                    current = filtered;
                }
            }
            result.extend(current);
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
                    match key {
                        ".peer" => e.peer(),
                        ".dev" => e.kind == EdgeType::Dev,
                        _ => e.optional(),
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
fn path_pattern(args: &str) -> String {
    let value = unquote(args);
    if value.starts_with('/') {
        return value;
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

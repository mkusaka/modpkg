//! Port of lib/override-set.js. Rule IDs are indexes in a per-project arena.
use crate::{Edge, Error, Node, Tree};
use indexmap::IndexMap;
use modpkg_node_semver::{satisfies, Range};
use modpkg_npm_package_arg::{npa, resolve, Kind};
use serde_json::Value;
use std::{
    collections::{HashSet, VecDeque},
    path::Path,
};

#[derive(Debug, Default)]
pub struct Rule {
    pub name: String,
    pub key: String,
    pub key_spec: String,
    pub value: String,
    pub children: IndexMap<String, usize>,
    parent: Option<usize>,
}
#[derive(Debug)]
pub struct OverrideSet {
    rules: Vec<Rule>,
}

/// Nodes in a project share a single arena. Context equality is semantic
/// even when two independently loaded trees have different rule IDs.
#[derive(Clone, Debug)]
pub(crate) struct Context {
    rules: std::sync::Arc<OverrideSet>,
    id: usize,
}

impl PartialEq for Context {
    fn eq(&self, other: &Self) -> bool {
        self.rules.is_equal(self.id, Some((&other.rules, other.id)))
    }
}
impl Eq for Context {}

impl Context {
    pub(crate) fn entries(&self) -> impl Iterator<Item = (&str, &str)> {
        self.rules.ruleset(self.id).into_values().map(move |id| {
            let rule = self.rules.rule(id);
            (rule.key.as_str(), rule.value.as_str())
        })
    }

    pub(crate) fn conflicts_with(&self, other: &Self) -> bool {
        self.rules.conflicts_with(self.id, &other.rules, other.id)
    }

    pub(crate) fn child(&self, edge: &crate::Edge) -> Self {
        Self {
            rules: self.rules.clone(),
            id: self
                .rules
                .get_edge_rule(self.id, &edge.name, &edge.raw_spec),
        }
    }
}

impl PartialEq for OverrideSet {
    fn eq(&self, other: &Self) -> bool {
        self.is_equal(Self::ROOT, Some((other, Self::ROOT)))
    }
}
impl Eq for OverrideSet {}

impl OverrideSet {
    pub const ROOT: usize = 0;

    pub fn new(overrides: &Value) -> Result<Self, Error> {
        let mut root = Self {
            rules: vec![Rule::default()],
        };
        root.load(0, overrides)?;
        Ok(root)
    }

    fn load(&mut self, parent: usize, entries: &Value) -> Result<(), Error> {
        if parent == Self::ROOT && !entries.is_object() {
            return Err(Error::new("EOVERRIDE", "Expected overrides object"));
        }
        // Object.entries enumerates nested arrays as numeric package
        // names. Root package normalization still requires an object.
        for (key, overrides) in crate::node::dependency_entries(entries) {
            if key == "." {
                continue;
            }
            let mut spec =
                npa(&key, Path::new(".")).map_err(|e| Error::new("EOVERRIDE", e.to_string()))?;
            let name = spec
                .name
                .take()
                .ok_or_else(|| Error::new("EOVERRIDE", format!("Override without name: {key}")))?;
            // npm clears the name before stringifying the parsed key.
            // Local requests use the normalized saveSpec, not the raw path.
            let key_spec = spec.to_string();
            let value = match overrides {
                Value::String(s) => s,
                // Boxed scalars and arrays have no dot property.
                Value::Bool(_) | Value::Number(_) | Value::Array(_) => &key_spec,
                Value::Object(m) => match m.get(".") {
                    None => &key_spec,
                    // An empty string becomes '*' before the fallback.
                    Some(Value::String(s)) => s,
                    Some(value) if !crate::node::truthy(value) => &key_spec,
                    _ => {
                        return Err(Error::new(
                            "EOVERRIDE",
                            format!("Invalid override for {key}"),
                        ))
                    }
                },
                _ => {
                    return Err(Error::new(
                        "EOVERRIDE",
                        format!("Invalid override for {key}"),
                    ))
                }
            };
            let child = self.rules.len();
            let key = key.into_owned();
            self.rules[parent].children.insert(key.clone(), child);
            self.rules.push(Rule {
                name,
                key,
                value: if value.is_empty() {
                    "*".to_owned()
                } else {
                    value.clone()
                },
                key_spec,
                parent: Some(parent),
                children: IndexMap::new(),
            });
            if overrides.is_object() || overrides.is_array() {
                self.load(child, overrides)?;
            }
        }
        Ok(())
    }

    pub fn rule(&self, id: usize) -> &Rule {
        &self.rules[id]
    }

    fn ancestry(&self, start: usize) -> impl Iterator<Item = usize> + '_ {
        std::iter::successors(Some(start), |i| self.rule(*i).parent)
    }

    pub fn ruleset(&self, start: usize) -> IndexMap<&str, usize> {
        let mut set = IndexMap::new();
        for id in self.ancestry(start) {
            let rule = self.rule(id);
            for (key, child) in &rule.children {
                set.entry(key.as_str()).or_insert(*child);
            }
            if id != Self::ROOT {
                set.entry(&rule.key).or_insert(id);
            }
        }
        set
    }

    pub fn get_edge_rule(&self, source: usize, name: &str, raw: &str) -> usize {
        self.try_get_edge_rule(source, name, raw).unwrap_or(source)
    }

    // A tag or local request accepts a named override without comparing
    // versions. Only a matching range-bearing request parses the rule key.
    fn try_get_edge_rule(&self, source: usize, name: &str, raw: &str) -> Result<usize, Error> {
        for id in self.ruleset(source).into_values() {
            let rule = self.rule(id);
            if rule.name != name {
                continue;
            }
            if rule.key_spec == "*" {
                return Ok(id);
            }
            // getEdgeRule parses only after matching the name and
            // checking for '*'. A malformed request at that point is
            // a parser error, not a miss that can fall through.
            let spec = resolve(Some(name), raw, Path::new("."))
                .map_err(|error| Error::new(error.code, error.message))?;
            let spec = spec.sub_spec.as_deref().unwrap_or(&spec);
            let range = match spec.kind {
                Kind::Git => spec.git_range.as_deref(),
                Kind::Version | Kind::Range => spec.fetch_spec.as_deref(),
                _ => return Ok(id),
            };
            let Some(range) = range else {
                continue;
            };
            if modpkg_node_semver::intersects(range, rule.key_spec.as_str())
                .map_err(|error| Error::new("EOVERRIDE", error.to_string()))?
            {
                return Ok(id);
            }
        }
        Ok(source)
    }

    pub fn get_matching_rule(&self, source: usize, name: &str, version: &str) -> Option<usize> {
        self.ruleset(source).into_values().find(|id| {
            let rule = self.rule(*id);
            rule.name == name
                && (satisfies(version, &rule.key_spec) || satisfies(version, &rule.value))
        })
    }

    pub fn get_node_rule(&self, source: usize, name: &str, version: &str) -> usize {
        self.get_matching_rule(source, name, version)
            .unwrap_or(source)
    }

    /// Node IDs belong to one project arena. Compare paths and the full
    /// rule hierarchy when checking overrides from separately loaded trees.
    pub fn is_equal(&self, id: usize, other: Option<(&Self, usize)>) -> bool {
        let Some((other, other_id)) = other else {
            return false;
        };
        if std::ptr::eq(self, other) {
            return id == other_id;
        }
        if self.rules.len() != other.rules.len()
            || !self
                .ancestry(id)
                .map(|i| &self.rule(i).key)
                .eq(other.ancestry(other_id).map(|i| &other.rule(i).key))
        {
            return false;
        }
        let mut pending = vec![(Self::ROOT, Self::ROOT)];
        while let Some((a, b)) = pending.pop() {
            let (left, right) = (self.rule(a), other.rule(b));
            if left.value != right.value || left.children.len() != right.children.len() {
                return false;
            }
            for (key, &child) in &left.children {
                let Some(&match_id) = right.children.get(key) else {
                    return false;
                };
                pending.push((child, match_id));
            }
        }
        true
    }

    pub fn find_common_ancestor(&self, a: usize, other: &Self, b: usize) -> Option<usize> {
        for right in other.ancestry(b) {
            if let Some(left) = self
                .ancestry(a)
                .find(|&left| self.is_equal(left, Some((other, right))))
            {
                return Some(left);
            }
        }
        None
    }

    pub fn conflicts_with(&self, a: usize, other: &Self, b: usize) -> bool {
        if self
            .ancestry(a)
            .any(|id| self.is_equal(id, Some((other, b))))
            || other
                .ancestry(b)
                .any(|id| self.is_equal(a, Some((other, id))))
        {
            return false;
        }
        self.conflicting_rules(a, other, b)
    }

    pub fn have_conflicting_rules(&self, a: usize, b: usize) -> bool {
        self.conflicting_rules(a, self, b)
    }

    fn conflicting_rules(&self, a: usize, rhs: &Self, b: usize) -> bool {
        let other = rhs.ruleset(b);
        for (key, id) in self.ruleset(a) {
            let Some(&second_id) = other.get(key) else {
                continue;
            };
            if std::ptr::eq(self, rhs) && id == second_id {
                continue;
            }
            let first = &self.rule(id).value;
            let second = &rhs.rule(second_id).value;
            if first.starts_with('$') || second.starts_with('$') {
                continue;
            }
            if let (Ok(x), Ok(y)) = (Range::parse(first), Range::parse(second)) {
                // A shared rule in separately loaded arenas is still
                // equal, even if its range has no solutions. Defer the
                // structural comparison until a potential conflict.
                if matches!(x.try_intersects(Some(&y)), Ok(false))
                    && !self.is_equal(id, Some((rhs, second_id)))
                {
                    return true;
                }
            }
        }
        false
    }

    pub fn find_specific_override_set(&self, a: usize, b: usize) -> Option<usize> {
        if self.ancestry(b).any(|id| id == a) {
            return Some(b);
        }
        if self.ancestry(a).any(|id| id == b) {
            return Some(a);
        }
        if self.have_conflicting_rules(a, b) {
            return None;
        }
        self.find_common_ancestor(a, self, b)
    }
}

fn reference(name: &str, pkg: &Value) -> Option<String> {
    [
        "devDependencies",
        "optionalDependencies",
        "dependencies",
        "peerDependencies",
    ]
    .iter()
    .find_map(|field| {
        let requests = &pkg[*field];
        if let Some(text) = requests.as_str() {
            return crate::node::string_index(text, name);
        }
        crate::node::dependency_metadata(requests, name)?
            .as_str()
            .filter(|v| !v.is_empty())
            .map(str::to_owned)
    })
}

impl Context {
    pub(crate) fn root(package: &Value) -> Result<Option<Self>, Error> {
        let Some(raw) = package.get("overrides") else {
            return Ok(None);
        };
        // PackageJson.syncNormalize ignores non-object and empty root
        // overrides. Child rules still go through OverrideSet::new.
        if raw.as_object().is_none_or(serde_json::Map::is_empty) {
            return Ok(None);
        }
        Ok(Some(Self {
            rules: std::sync::Arc::new(OverrideSet::new(raw)?),
            id: OverrideSet::ROOT,
        }))
    }

    pub(crate) fn rule(&self) -> &Rule {
        self.rules.rule(self.id)
    }

    fn specific(&self, other: &Self) -> Option<Self> {
        let rules = &self.rules;
        if std::sync::Arc::ptr_eq(rules, &other.rules) {
            let id = rules.find_specific_override_set(self.id, other.id)?;
            return Some(Self {
                rules: rules.clone(),
                id,
            });
        }
        // Detached nodes may have been loaded from independent arenas.
        // Only semantic matches can relate the IDs in different arenas.
        let above = |id| rules.is_equal(self.id, Some((&other.rules, id)));
        if other.rules.ancestry(other.id).any(above) {
            return Some(other.clone());
        }
        let below = |id| rules.is_equal(id, Some((&other.rules, other.id)));
        if rules.ancestry(self.id).any(below) {
            return Some(self.clone());
        }
        if self.conflicts_with(other) {
            return None;
        }
        let id = rules.find_common_ancestor(self.id, &other.rules, other.id)?;
        Some(Self {
            rules: rules.clone(),
            id,
        })
    }

    fn applies_to(&self, name: &str, version: &str, source: &Self) -> bool {
        let rule = self.rule();
        rule.name == name && rule.value == version && self != source
    }
}

impl Rule {
    fn apply(&self, edge: &mut Edge, root: &Value, package: &Value) -> Result<(), Error> {
        edge.reset_override(package);
        if self.name != edge.name || self.value == "*" {
            return Ok(());
        }
        let value = if let Some(name) = self.value.strip_prefix('$') {
            reference(name, root)
                .or_else(|| reference(name, package))
                .ok_or_else(|| {
                    Error::new(
                        "EOVERRIDE",
                        format!("Unable to resolve reference {}", self.value),
                    )
                })?
        } else {
            self.value.clone()
        };
        edge.spec = value;
        edge.override_key = Some(self.key_spec.clone());
        Ok(())
    }
}

fn assert_direct(edge: &Edge) -> Result<(), Error> {
    if edge.override_key.is_some() && edge.spec != edge.raw_spec {
        return Err(Error::new(
            "EOVERRIDE",
            format!(
                "Override for {}@{} conflicts with direct dependency",
                edge.name, edge.raw_spec
            ),
        ));
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum OverrideUpdate {
    Changed,
    Unchanged,
    Conflict,
}

impl Node {
    /// Initialize a detached root before attaching children. As in Arborist's
    /// constructor, this step is separate from assertRootOverrides. Loading
    /// an actual or ideal tree always enforces the direct dependency check.
    pub fn load_root_overrides(&mut self) -> Result<(), Error> {
        if !self.location.is_empty() {
            return Err(Error::new("EOVERRIDE", "Expected a project root"));
        }
        let context = Context::root(&self.package)?;
        self.install_context(context, None)
    }

    fn incoming_context(&self, parent: &Node) -> Option<Context> {
        let context = parent.override_context.as_ref()?;
        Some(context.child(parent.edges_out.get(&self.name)?))
    }

    /// Update a detached node when it gains an incoming edge. An unrelated
    /// override arena must never overwrite the context already in use.
    pub fn inherit_overrides(
        &mut self,
        root: &Node,
        parent: &Node,
    ) -> Result<OverrideUpdate, Error> {
        let Some(mut next) = self.incoming_context(parent) else {
            return Ok(OverrideUpdate::Unchanged);
        };
        if let Some(old) = &self.override_context {
            let Some(merged) = old.specific(&next) else {
                return Ok(OverrideUpdate::Conflict);
            };
            if old == &merged {
                return Ok(OverrideUpdate::Unchanged);
            }
            next = merged;
        }
        self.install_context(Some(next), Some(&root.package))?;
        Ok(OverrideUpdate::Changed)
    }

    /// Recalculate a detached node's rules using the surviving consumers.
    /// With no remaining context, outgoing edges keep their last effective
    /// requests until a new context arrives or the edges are reloaded.
    pub fn remove_override_source(
        &mut self,
        root: &Node,
        removed: &Node,
        remaining: &[&Node],
    ) -> Result<bool, Error> {
        let Some(current) = &self.override_context else {
            return Ok(false);
        };
        if self.incoming_context(removed).as_ref() != Some(current) {
            return Ok(false);
        }
        let mut next: Option<Context> = None;
        for parent in remaining {
            let incoming = self.incoming_context(parent);
            next = match (incoming, next) {
                (Some(context), Some(old)) => context.specific(&old),
                (context, _) => context,
            };
        }
        if next.as_ref() == Some(current) {
            return Ok(false);
        }
        if next.is_none() {
            self.override_context = None;
        } else {
            self.install_context(next, Some(&root.package))?;
        }
        Ok(true)
    }

    pub(crate) fn install_context(
        &mut self,
        context: Option<Context>,
        root: Option<&Value>,
    ) -> Result<(), Error> {
        let root = root.unwrap_or(&self.package);
        let mut edges = self.edges_out.clone();
        for edge in edges.values_mut() {
            if let Some(active) = &context {
                let child = active
                    .rules
                    .try_get_edge_rule(active.id, &edge.name, &edge.raw_spec)?;
                active.rules.rule(child).apply(edge, root, &self.package)?;
            } else if edge.override_key.is_some() {
                edge.reset_override(&self.package);
            }
        }
        self.edges_out = edges;
        self.override_context = context;
        Ok(())
    }

    pub fn assert_root_overrides(&self) -> Result<(), Error> {
        if self.location.is_empty() && self.override_context.is_some() {
            for edge in self.edges_out.values() {
                assert_direct(edge)?;
            }
        }
        Ok(())
    }

    pub fn has_overrides(&self) -> bool {
        self.override_context.is_some()
    }
}

impl Tree {
    /// An inherited ruleset alone does not mean this package was overridden.
    /// npm requires a version match on an incoming edge and a change of
    /// context at that exact edge, not merely a rewritten dependency spec.
    pub fn overridden(&self, node: &Node) -> bool {
        let Some(context) = &node.override_context else {
            return false;
        };
        if context.rule().name != node.name || context.rule().value.is_empty() {
            return false;
        }
        let version = self.attached_version(node);
        self.live_incoming(node).any(|(source, edge)| {
            source
                .override_context
                .as_ref()
                .is_some_and(|parent| parent.child(edge).applies_to(&node.name, version, parent))
        })
    }
}

impl Tree {
    // A link only forwards rules that can match a dependency in its target
    // subtree. Include unresolved edges and follow links across cycles.
    fn link_override_matches(
        &self,
        location: &str,
        rules: &OverrideSet,
        context: usize,
        misses: &mut HashSet<String>,
    ) -> Result<bool, Error> {
        let Some(first) = self.inventory.get(location) else {
            return Ok(false);
        };
        let mut seen = HashSet::new();
        let mut stack = vec![first];
        while let Some(node) = stack.pop() {
            let loc = node.location.as_str();
            if misses.contains(loc) || !seen.insert(loc) {
                continue;
            }
            if let Some(target) = &node.target {
                stack.extend(self.inventory.get(target));
                continue;
            }
            for edge in node.edges_out.values() {
                let id = rules.try_get_edge_rule(context, &edge.name, &edge.raw_spec)?;
                if rules.rule(id).name == edge.name {
                    return Ok(true);
                }
                if let Some(to) = &edge.to {
                    stack.extend(self.inventory.get(to));
                }
            }
        }
        // Only cache a completed negative search. A partially visited cycle
        // can still lead to a matching edge elsewhere in the traversal.
        misses.extend(seen.into_iter().map(str::to_owned));
        Ok(false)
    }

    pub(crate) fn apply_overrides(&mut self) -> Result<(), Error> {
        self.propagate_overrides(true)
    }

    pub(crate) fn propagate_overrides(&mut self, assert_root: bool) -> Result<(), Error> {
        // Reparenting or synthesizing a link also reloads edges. Keep
        // actual workspace discovery semantics throughout those updates.
        let actual = self.inventory.scanned_packages;
        let Some(root) = self.root() else {
            return Ok(());
        };
        let Some(context) = Context::root(&root.package)? else {
            return Ok(());
        };
        let rules = context.rules;
        let pkg = root.package.clone();
        let mut queue = VecDeque::from([(String::new(), OverrideSet::ROOT)]);
        if actual {
            // #loadFSNode(useRootOverrides) initializes an unlinked
            // workspace from its own manifest. No incoming workspace
            // edge exists yet, so walking the root alone misses it.
            for edge in root.edges_out.values().filter(|edge| edge.workspace()) {
                let Some(path) = edge.raw_spec.strip_prefix("file:") else {
                    continue;
                };
                let Some(member) = self.inventory.get(path) else {
                    continue;
                };
                let mut sources = self.inventory.query("realpath", Some(path));
                let linked = sources.any(|n| n.target.is_some());
                if path.is_empty() || member.target.is_some() || linked {
                    continue;
                }
                let name = member.declared_name().unwrap_or_default();
                let rule = rules.get_node_rule(OverrideSet::ROOT, name, member.version());
                queue.push_back((path.to_owned(), rule));
            }
        }
        // Rebuild context assignments from the live graph. Old contexts
        // must not influence propagation after an incoming edge disappears.
        for node in self.inventory.nodes.values_mut() {
            node.override_context = None;
        }
        let mut seen = HashSet::new();
        let mut assigned = IndexMap::new();
        let mut misses = std::collections::HashMap::new();
        while let Some((location, context)) = queue.pop_front() {
            let context = if let Some(existing) = assigned.get(&location) {
                // Keep the first consumer's context on incompatible shared
                // providers. The other edge is invalid and can be nested
                // separately during placement. Leaf nodes need no overrides.
                let Some(merged) = rules.find_specific_override_set(*existing, context) else {
                    continue;
                };
                merged
            } else {
                context
            };
            if !seen.insert((location.clone(), context)) {
                continue;
            }
            assigned.insert(location.clone(), context);
            let source = &mut self.inventory.nodes[&location];
            source.override_context = Some(Context {
                rules: rules.clone(),
                id: context,
            });
            if let Some(target) = source.target.clone() {
                let absent = misses.entry(context).or_default();
                if self.link_override_matches(&target, &rules, context, absent)? {
                    queue.push_back((target, context));
                }
                continue;
            }
            let mut resolved = Vec::new();
            for edge in source.edges_out.values_mut() {
                let child = rules.try_get_edge_rule(context, &edge.name, &edge.raw_spec)?;
                rules.rule(child).apply(edge, &pkg, &source.package)?;
                // Actual workspace requests are synthetic. Their original
                // direct declarations were checked before setWorkspaces.
                if assert_root && location.is_empty() && !(actual && edge.workspace()) {
                    assert_direct(edge)?;
                }
                if let Some(to) = &edge.to {
                    resolved.push((edge.name.clone(), to.clone(), child));
                }
            }
            // An ancestor provider may temporarily be visible through a
            // sibling's incompatible override. Only propagate rule contexts
            // through satisfied edges. Placement will nest the missing version.
            for (name, to, child) in resolved {
                if self.edge_valid(&self.inventory.nodes[&location].edges_out[&name]) {
                    queue.push_back((to, child));
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod node_tests;

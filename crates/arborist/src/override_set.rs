//! Port of lib/override-set.js. Rule IDs are indexes in a per-project arena.
use crate::{Error, Tree};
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
        let children = entries
            .as_object()
            .ok_or_else(|| Error::new("EOVERRIDE", "Expected overrides object"))?;
        for (key, overrides) in children {
            if key == "." {
                continue;
            }
            let spec =
                npa(key, Path::new(".")).map_err(|e| Error::new("EOVERRIDE", e.to_string()))?;
            let name = spec
                .name
                .ok_or_else(|| Error::new("EOVERRIDE", format!("Override without name: {key}")))?;
            let value = match overrides {
                Value::String(s) => s,
                Value::Object(m) => match m.get(".") {
                    None => &spec.raw_spec,
                    Some(Value::String(s)) => s,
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
            self.rules[parent].children.insert(key.clone(), child);
            self.rules.push(Rule {
                name,
                key: key.clone(),
                value: if value.is_empty() {
                    "*".to_owned()
                } else {
                    value.clone()
                },
                key_spec: spec.raw_spec,
                parent: Some(parent),
                children: IndexMap::new(),
            });
            if overrides.is_object() {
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
        for id in self.ruleset(source).into_values() {
            let rule = self.rule(id);
            if rule.name != name {
                continue;
            }
            if rule.key_spec == "*" {
                return id;
            }
            let Ok(spec) = resolve(Some(name), raw, Path::new(".")) else {
                continue;
            };
            let spec = spec.sub_spec.as_deref().unwrap_or(&spec);
            let range = match spec.kind {
                Kind::Git => spec.git_range.as_deref(),
                Kind::Version | Kind::Range => spec.fetch_spec.as_deref(),
                _ => return id,
            };
            if let (Some(a), Ok(b)) = (
                range.and_then(|s| Range::parse(s).ok()),
                Range::parse(&rule.key_spec),
            ) {
                if a.intersects(&b) {
                    return id;
                }
            }
        }
        source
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

    pub fn have_conflicting_rules(&self, a: usize, b: usize) -> bool {
        let other = self.ruleset(b);
        for (key, id) in self.ruleset(a) {
            let Some(&second) = other.get(key) else {
                continue;
            };
            if id == second {
                continue;
            }
            let first = &self.rule(id).value;
            let second = &self.rule(second).value;
            if first.starts_with('$') || second.starts_with('$') {
                continue;
            }
            if let (Ok(x), Ok(y)) = (Range::parse(first), Range::parse(second)) {
                if !x.intersects(&y) {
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
        self.ancestry(b)
            .find(|id| self.ancestry(a).any(|ancestor| ancestor == *id))
    }
}

fn reference<'a>(name: &str, pkg: &'a Value) -> Option<&'a str> {
    [
        "devDependencies",
        "optionalDependencies",
        "dependencies",
        "peerDependencies",
    ]
    .iter()
    .find_map(|field| pkg[*field][name].as_str().filter(|v| !v.is_empty()))
}

impl Tree {
    pub(crate) fn apply_overrides(&mut self) -> Result<(), Error> {
        let Some(root) = self.root() else {
            return Ok(());
        };
        let Some(overrides) = root.package.get("overrides") else {
            return Ok(());
        };
        let rules = OverrideSet::new(overrides)?;
        let pkg = root.package.clone();
        let mut queue = VecDeque::from([(String::new(), OverrideSet::ROOT)]);
        let mut seen = HashSet::new();
        let mut assigned = IndexMap::new();
        while let Some((location, context)) = queue.pop_front() {
            let context = if let Some(existing) = assigned.get(&location) {
                rules
                    .find_specific_override_set(*existing, context)
                    .ok_or_else(|| {
                        Error::new(
                            "ERESOLVE",
                            format!("Conflicting override sets at {location}"),
                        )
                    })?
            } else {
                context
            };
            if !seen.insert((location.clone(), context)) {
                continue;
            }
            assigned.insert(location.clone(), context);
            let source = &mut self.inventory.nodes[&location];
            if let Some(target) = &source.target {
                queue.push_back((target.clone(), context));
            }
            let mut resolved = Vec::new();
            for edge in source.edges_out.values_mut() {
                let child = rules.get_edge_rule(context, &edge.name, &edge.raw_spec);
                let rule = rules.rule(child);
                edge.spec = crate::arborist::local::archive_request(
                    &location,
                    &source.package,
                    &edge.raw_spec,
                )
                .unwrap_or_else(|| edge.raw_spec.clone());
                edge.override_key = None;
                if rule.name == edge.name && rule.value != "*" {
                    let value = if let Some(name) = rule.value.strip_prefix('$') {
                        reference(name, &pkg)
                            .or_else(|| reference(name, &source.package))
                            .ok_or_else(|| {
                                Error::new(
                                    "EOVERRIDE",
                                    format!("Unable to resolve reference {}", rule.value),
                                )
                            })?
                    } else {
                        &rule.value
                    };
                    if location.is_empty() && value != edge.raw_spec {
                        return Err(Error::new(
                            "EOVERRIDE",
                            format!(
                                "Override for {}@{} conflicts with direct dependency",
                                edge.name, edge.raw_spec
                            ),
                        ));
                    }
                    edge.spec = value.to_owned();
                    edge.override_key = Some(rule.key_spec.clone());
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

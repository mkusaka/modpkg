//! Arborist lib/vuln.js. Resolve cyclic advisory references by package name.
use crate::{Node, Tree};
use modpkg_node_semver::{ranges::simplify_with, Options, Range, SemVer};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

const OPTIONS: Options = Options {
    loose: true,
    include_prerelease: true,
};

pub(crate) fn direct(tree: Option<&Tree>, node: &Node) -> bool {
    node.edges_in.iter().any(|(from, _)| {
        from.is_empty()
            || tree.is_some_and(|t| t.inventory.get(from).is_some_and(|n| t.is_workspace(n)))
    })
}

pub struct Vuln {
    name: String,
    advisories: Vec<Value>,
    via: BTreeSet<String>,
    effects: BTreeSet<String>,
    nodes: BTreeSet<String>,
    range: String,
    direct: bool,
    fix: Value,
    pub fix_blocked_by_release_age: bool,
}

impl Vuln {
    pub fn new(name: &str, advisory: Value) -> Self {
        let mut vuln = Self {
            name: name.into(),
            advisories: Vec::new(),
            via: BTreeSet::new(),
            effects: BTreeSet::new(),
            nodes: BTreeSet::new(),
            range: String::new(),
            direct: false,
            fix: json!(true),
            fix_blocked_by_release_age: false,
        };
        vuln.add_advisory(advisory);
        vuln
    }

    fn refresh(&mut self) {
        self.range = self
            .advisories
            .iter()
            .filter_map(|a| a["range"].as_str())
            .collect::<Vec<_>>()
            .join(" || ");
    }

    pub fn add_advisory(&mut self, advisory: Value) {
        if !self.advisories.contains(&advisory) {
            self.advisories.push(advisory);
            self.refresh();
        }
    }

    pub fn range(&self) -> &str {
        &self.range
    }

    fn versions(&self) -> Vec<&str> {
        self.advisories
            .first()
            .and_then(|a| a["versions"].as_array())
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect()
    }

    pub fn simple_range(&mut self) -> &str {
        if let Ok(simple) = simplify_with(&self.versions(), self.range.as_str(), OPTIONS) {
            self.range = simple;
        }
        &self.range
    }

    pub fn severity(&self) -> Option<&'static str> {
        ["critical", "high", "moderate", "low", "info"]
            .into_iter()
            .find(|s| self.advisories.iter().any(|a| a["severity"] == *s))
    }

    pub fn test_spec(&self, spec: &str) -> bool {
        let Ok(parsed) = modpkg_npm_package_arg::npa(spec, std::path::Path::new(".")) else {
            return true;
        };
        if parsed.registry != Some(true) {
            return true;
        }
        let spec = parsed.sub_spec.as_ref().map_or(spec, |s| &s.raw_spec);
        let Ok(wanted) = Range::parse_with(spec, Options::default()) else {
            return true;
        };
        let affected = Range::parse_with(&self.range, OPTIONS);
        !self.versions().iter().any(|v| {
            SemVer::parse_with(v, OPTIONS).is_ok_and(|version| {
                wanted.test(&version) && !affected.as_ref().is_ok_and(|r| r.test(&version))
            })
        })
    }

    pub fn is_vulnerable(&mut self, tree: &Tree, node: &Node) -> bool {
        let Some(raw) = node.version.as_deref() else {
            return false;
        };
        let Ok(version) = SemVer::parse_with(raw, OPTIONS) else {
            return false;
        };
        if self.advisories.iter().any(|a| {
            if let Some(versions) = a["vulnerableVersions"].as_array() {
                return versions.iter().any(|v| v == raw);
            }
            a["range"]
                .as_str()
                .and_then(|s| Range::parse_with(s, OPTIONS).ok())
                .is_some_and(|r| r.test(&version))
        }) {
            self.nodes.insert(node.location.clone());
            self.direct |= direct(Some(tree), node);
            return true;
        }
        false
    }

    pub fn fix_available(&self) -> &Value {
        &self.fix
    }

    pub fn to_json(&mut self) -> Value {
        self.simple_range();
        let mut via = self.advisories.clone();
        for entry in &mut via {
            if entry["type"] == "metavuln" {
                *entry = entry["dependency"].clone();
            } else if let Some(obj) = entry.as_object_mut() {
                for key in ["id", "versions", "vulnerableVersions"] {
                    obj.remove(key);
                }
            }
        }
        use crate::audit_report::source_label;
        let english = icu_collator::Collator::try_new(
            icu_locale_core::locale!("en").into(),
            Default::default(),
        )
        .expect("compiled English collation data");
        via.sort_by(|a, b| english.compare(&source_label(a), &source_label(b)));
        let mut effects: Vec<_> = self.effects.iter().collect();
        let mut nodes: Vec<_> = self.nodes.iter().collect();
        effects.sort_by(|a, b| english.compare(a, b));
        nodes.sort_by(|a, b| english.compare(a, b));
        let mut record = json!({
            "name":self.name, "severity":self.severity(), "isDirect":self.direct,
            "via":via, "effects":effects, "nodes":nodes,
            "range":self.range, "fixAvailable":self.fix
        });
        if self.fix_blocked_by_release_age {
            record["fixBlockedByReleaseAge"] = json!(true);
        }
        record
    }
}

#[derive(Default)]
pub struct VulnGraph(BTreeMap<String, Vuln>);

impl VulnGraph {
    pub fn insert(&mut self, vuln: Vuln) {
        self.0.insert(vuln.name.clone(), vuln);
    }

    pub fn get_mut(&mut self, name: &str) -> Option<&mut Vuln> {
        self.0.get_mut(name)
    }

    pub fn add_via(&mut self, name: &str, dep: &str) {
        if !self.0.contains_key(name) || !self.0.contains_key(dep) {
            return;
        }
        self.0.get_mut(name).unwrap().via.insert(dep.into());
        self.0.get_mut(dep).unwrap().effects.insert(name.into());
        self.set_fix(name, self.0[name].fix.clone());
    }

    pub fn delete_via(&mut self, name: &str, dep: &str) {
        if let Some(v) = self.0.get_mut(name) {
            v.via.remove(dep);
        }
        if let Some(v) = self.0.get_mut(dep) {
            v.effects.remove(name);
        }
    }

    pub fn delete_advisory(&mut self, name: &str, advisory: &Value) {
        let Some(v) = self.0.get_mut(name) else {
            return;
        };
        v.advisories.retain(|a| a != advisory);
        v.refresh();
        let stale: Vec<_> = v
            .via
            .iter()
            .filter(|dep| !v.advisories.iter().any(|a| a["dependency"] == dep.as_str()))
            .cloned()
            .collect();
        for dep in stale {
            self.delete_via(name, &dep);
        }
    }

    pub fn set_fix(&mut self, name: &str, fix: Value) {
        let mut pending = vec![name.to_string()];
        while let Some(key) = pending.pop() {
            let Some(v) = self.0.get_mut(&key) else {
                continue;
            };
            v.fix = fix.clone();
            for dep in v.via.clone() {
                let current = &self.0[&dep].fix;
                if *current != fix
                    && (fix == false
                        || *current == true
                        || fix.is_object() && current["isSemVerMajor"] != true)
                {
                    pending.push(dep);
                }
            }
        }
    }
}

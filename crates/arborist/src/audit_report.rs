//! The bulk-advisory subset of @npmcli/arborist/lib/audit-report.js.
//! The bulk endpoint reports package advisories, not remediation or metavulnerabilities.
use crate::{Error, Node, Tree};
use modpkg_node_semver::{Options, Range, SemVer};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet, HashSet};

const LEVELS: [&str; 5] = ["info", "low", "moderate", "high", "critical"];
pub fn threshold(level: &str) -> Result<usize, Error> {
    if level == "none" {
        return Ok(LEVELS.len());
    }
    LEVELS
        .iter()
        .position(|&s| s == level)
        .ok_or_else(|| Error::new("EUSAGE", "invalid audit level"))
}

pub struct AuditReport<'a> {
    packages: BTreeMap<&'a str, Vec<&'a Node>>,
    dependencies: Value,
}
impl<'a> AuditReport<'a> {
    pub fn new(tree: &'a Tree, omit: &[String]) -> Self {
        let mut packages: BTreeMap<_, Vec<_>> = BTreeMap::new();
        let targets: HashSet<_> = tree
            .inventory
            .iter()
            .filter_map(|(_, n)| n.target.as_deref())
            .collect();
        let mut dependencies = json!({"prod":0,"dev":0,"optional":0,"peer":0,"peerOptional":0,"total":tree.inventory.iter().len().saturating_sub(1)});
        let omitted = |key: &str| omit.iter().any(|s| s == key);
        for (location, node) in tree.inventory.iter() {
            let mut prod = true;
            let mut skip = false;
            for key in ["dev", "optional", "peer", "peerOptional"] {
                if node.package[key] == true {
                    dependencies[key] = json!(dependencies[key].as_u64().unwrap() + 1);
                    prod = false;
                    skip |= omitted(key);
                }
            }
            if prod {
                dependencies["prod"] = json!(dependencies["prod"].as_u64().unwrap() + 1);
            }
            if node.package["devOptional"] == true && omitted("dev") && omitted("optional") {
                skip = true;
            }
            if skip
                || location.is_empty()
                || node.target.is_some()
                || targets.contains(location)
                || node.version.as_deref().is_none_or(str::is_empty)
            {
                continue;
            }
            packages.entry(node.package_name()).or_default().push(node);
        }
        Self {
            packages,
            dependencies,
        }
    }
    pub fn prepare_bulk_data(&self) -> BTreeMap<&str, BTreeSet<&str>> {
        self.packages
            .iter()
            .map(|(&name, nodes)| {
                (
                    name,
                    nodes.iter().filter_map(|n| n.version.as_deref()).collect(),
                )
            })
            .collect()
    }
    pub fn report(&self, bulk: &Value, level: usize) -> Result<(Value, bool), Error> {
        let invalid = || Error::new("EAUDIT", "Invalid registry advisory response");
        let data = bulk.as_object().ok_or_else(invalid)?;
        let mut counts = json!({"info":0,"low":0,"moderate":0,"high":0,"critical":0,"total":0});
        let mut vulnerabilities = BTreeMap::new();
        let mut fail = false;
        let opts = Options {
            loose: true,
            include_prerelease: true,
        };
        for (name, advisories) in data {
            let candidates = self.packages.get(name.as_str()).ok_or_else(invalid)?;
            let mut severity = 0;
            let mut direct = false;
            let mut nodes = BTreeSet::new();
            let mut ranges = BTreeSet::new();
            let mut via = Vec::new();
            for advisory in advisories.as_array().ok_or_else(invalid)? {
                let spec = advisory["vulnerable_versions"]
                    .as_str()
                    .ok_or_else(invalid)?;
                let range = Range::parse_with(spec, opts).map_err(|_| invalid())?;
                let mut matches = false;
                for node in candidates {
                    let version = SemVer::parse_with(node.version.as_deref().unwrap(), opts)
                        .map_err(|_| invalid())?;
                    if range.test(&version) {
                        nodes.insert(node.location.as_str());
                        direct |= node.edges_in.iter().any(|(parent, _)| parent.is_empty());
                        matches = true;
                    }
                }
                if !matches {
                    continue;
                }
                let rank = LEVELS
                    .iter()
                    .position(|&s| advisory["severity"] == s)
                    .ok_or_else(invalid)?;
                severity = severity.max(rank);
                ranges.insert(spec);
                let mut entry = json!({"source":advisory["id"],"name":name,"dependency":name,"title":advisory["title"],"url":advisory["url"],"severity":LEVELS[rank],"range":spec});
                for key in ["cwe", "cvss"] {
                    if let Some(v) = advisory.get(key) {
                        entry[key] = v.clone();
                    }
                }
                via.push(entry);
            }
            if nodes.is_empty() {
                continue;
            }
            let key = LEVELS[severity];
            counts[key] = json!(counts[key].as_u64().unwrap() + 1);
            fail |= severity >= level;
            let range = ranges.into_iter().collect::<Vec<_>>().join(" || ");
            vulnerabilities.insert(name,json!({"name":name,"severity":key,"isDirect":direct,"via":via,"effects":[],"range":range,"nodes":nodes,"fixAvailable":null}));
        }
        counts["total"] = json!(vulnerabilities.len());
        Ok((
            json!({"auditReportVersion":2,"vulnerabilities":vulnerabilities,"metadata":{"vulnerabilities":counts,"dependencies":self.dependencies}}),
            fail,
        ))
    }
}

//! Render caller-supplied package relationships and repair decisions.
//! This module does not compute advisory ranges or choose replacement versions.
use super::{AuditReport, Error};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy)]
pub enum Repair<'a> {
    Available(bool),
    Update {
        name: &'a str,
        version: &'a str,
        major: bool,
    },
}

/// A resolved package record, in dependency-first order. Use empty locations
/// and via to attach only a repair decision to an existing bulk entry.
/// When via is nonempty, range and severity describe the combined record.
pub struct PackageDetail<'a> {
    pub name: &'a str,
    pub locations: &'a [&'a str],
    pub via: &'a [&'a str],
    pub range: &'a str,
    pub severity: &'a str,
    pub repair: Repair<'a>,
}

impl<'a> PackageDetail<'a> {
    pub fn repair(name: &'a str, repair: Repair<'a>) -> Self {
        Self {
            name,
            locations: &[],
            via: &[],
            range: "",
            severity: "",
            repair,
        }
    }
}

pub struct AuditSummary {
    pub json: Value,
    pub failed: bool,
    pub(super) level: usize,
    pub top_vulns: BTreeSet<String>,
}

impl AuditSummary {
    /// Delete a package after a stale lockfile match has been excluded.
    pub fn delete(&mut self, name: &str) -> bool {
        let Some(entries) = self.json["vulnerabilities"].as_object_mut() else {
            return false;
        };
        let Some(removed) = entries.remove(name) else {
            return false;
        };
        self.top_vulns.remove(name);
        self.failed = false;
        for record in entries.values_mut() {
            for field in ["via", "effects"] {
                if let Some(values) = record[field].as_array_mut() {
                    values.retain(|value| value != name);
                }
            }
            self.failed |= super::LEVELS
                .iter()
                .skip(self.level)
                .any(|s| record["severity"] == *s);
        }
        let counts = &mut self.json["metadata"]["vulnerabilities"];
        for key in ["total", removed["severity"].as_str().unwrap()] {
            counts[key] = json!(counts[key].as_u64().unwrap().saturating_sub(1));
        }
        true
    }
}

impl AuditReport<'_> {
    pub(super) fn project(
        &self,
        entries: &mut BTreeMap<String, Value>,
        details: &[PackageDetail<'_>],
    ) -> Result<BTreeSet<String>, Error> {
        let invalid = || Error::new("EAUDIT", "Invalid report details");
        let mut top = BTreeSet::new();
        // Resolve reachability before wiring effects. One record may
        // depend on several others that appear later in the report.
        loop {
            let before = entries.len();
            for detail in details {
                if entries.contains_key(detail.name)
                    || !detail.via.iter().any(|dep| entries.contains_key(*dep))
                {
                    continue;
                }
                if self.packages.get(detail.name).is_some_and(|nodes| {
                    nodes
                        .iter()
                        .any(|n| detail.locations.contains(&n.location.as_str()))
                }) {
                    entries.insert(
                        detail.name.to_owned(),
                        json!({
                            "name":detail.name,"severity":detail.severity,"isDirect":false,
                            "via":[],"effects":[],"range":detail.range,"nodes":[],"fixAvailable":null
                        }),
                    );
                }
            }
            if entries.len() == before {
                break;
            }
        }
        for detail in details {
            let name = detail.name;
            let Some(nodes) = self.packages.get(name) else {
                continue;
            };
            if !detail.via.is_empty() {
                let selected: Vec<_> = nodes
                    .iter()
                    .filter(|n| detail.locations.contains(&n.location.as_str()))
                    .collect();
                let via: BTreeSet<_> = detail
                    .via
                    .iter()
                    .copied()
                    .filter(|dep| entries.contains_key(*dep))
                    .collect();
                if selected.is_empty() || via.is_empty() {
                    continue;
                }
                for dep in &via {
                    let effects = entries.get_mut(*dep).ok_or_else(invalid)?["effects"]
                        .as_array_mut()
                        .ok_or_else(invalid)?;
                    effects.push(json!(name));
                }
                let record = entries.get_mut(name).ok_or_else(invalid)?;
                record["range"] = json!(detail.range);
                record["severity"] = json!(detail.severity);
                record["via"]
                    .as_array_mut()
                    .ok_or_else(invalid)?
                    .extend(via.into_iter().map(Value::from));
                for node in selected {
                    if crate::vuln::direct(self.tree, node) {
                        record["isDirect"] = json!(true);
                    }
                    let locations = record["nodes"].as_array_mut().ok_or_else(invalid)?;
                    let location = json!(node.location);
                    if !locations.contains(&location) {
                        locations.push(location);
                    }
                }
            }
            let Some(record) = entries.get_mut(name) else {
                continue;
            };
            record["fixAvailable"] = match detail.repair {
                Repair::Available(value) => json!(value),
                Repair::Update {
                    name,
                    version,
                    major,
                } => json!({"name":name,"version":version,"isSemVerMajor":major}),
            };
            if record["isDirect"] == true && record["fixAvailable"] != true {
                top.insert(name.to_owned());
            } else {
                top.remove(name);
            }
        }
        Ok(top)
    }
}

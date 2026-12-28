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
    pub top_vulns: BTreeSet<String>,
}

impl AuditReport<'_> {
    pub(super) fn project(
        &self,
        entries: &mut BTreeMap<String, Value>,
        details: &[PackageDetail<'_>],
    ) -> Result<BTreeSet<String>, Error> {
        let invalid = || Error::new("EAUDIT", "Invalid report details");
        let mut top = BTreeSet::new();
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
                let record = entries.entry(name.to_owned()).or_insert_with(
                    || json!({"name":name,"isDirect":false,"via":[],"effects":[],"nodes":[]}),
                );
                record["range"] = json!(detail.range);
                record["severity"] = json!(detail.severity);
                record["via"]
                    .as_array_mut()
                    .ok_or_else(invalid)?
                    .extend(via.into_iter().map(Value::from));
                for node in selected {
                    if node.edges_in.iter().any(|(parent, _)| parent.is_empty()) {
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

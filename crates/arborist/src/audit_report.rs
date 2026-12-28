//! The bulk-advisory subset of @npmcli/arborist/lib/audit-report.js.
//! The bulk endpoint reports package advisories, not remediation or metavulnerabilities.
mod calculate;
mod projection;
mod update;
pub use projection::{AuditSummary, PackageDetail, Repair};
pub use update::{ReleaseWindow, RootFix};

use crate::{Error, Flags, Node, Tree};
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

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub struct AuditOptions<'a> {
    pub audit: Option<bool>,
    pub offline: bool,
    pub omit: &'a [String],
    /// Inventory locations, not package names. An empty filter includes all locations.
    pub filter_set: &'a [&'a str],
}

impl AuditOptions<'_> {
    pub fn enabled(self) -> bool {
        self.audit != Some(false) && !self.offline
    }
}

type Payload<'a> = BTreeMap<&'a str, BTreeSet<&'a str>>;

/// An observer can inspect a failure without formatting registry responses
/// into ordinary CLI diagnostics. The body is provided explicitly by the caller.
pub enum AuditEvent<'a, E> {
    BulkRequest,
    Error(&'a E),
    ErrorBody(&'a str),
}

/// A failed transport has no registry report. Keep the original error so
/// callers can distinguish that state from an empty successful response.
pub struct AuditRun<E> {
    pub report: Option<Value>,
    pub error: Option<E>,
}

impl<E> AuditRun<E> {
    pub fn into_result(self) -> Result<Option<Value>, E> {
        match self.error {
            Some(error) => Err(error),
            None => Ok(self.report),
        }
    }
}

/// As in npm's AuditReport.set test, callers cannot insert arbitrary records.
/// Rust rejects this operation before the program runs.
///
/// ```compile_fail,E0599
/// use modpkg_arborist::audit_report::AuditReport;
/// let mut report = AuditReport::default();
/// report.set("foo", "bar");
/// ```
pub struct AuditReport<'a> {
    tree: Option<&'a Tree>,
    options: AuditOptions<'a>,
    packages: BTreeMap<&'a str, Vec<&'a Node>>,
    dependencies: Value,
}
impl Default for AuditReport<'_> {
    fn default() -> Self {
        Self::with_options(None, AuditOptions::default())
    }
}

impl<'a> AuditReport<'a> {
    pub fn new(tree: &'a Tree, omit: &'a [String]) -> Self {
        Self::with_options(
            Some(tree),
            AuditOptions {
                omit,
                ..Default::default()
            },
        )
    }

    pub fn with_options(tree: Option<&'a Tree>, options: AuditOptions<'a>) -> Self {
        Self::with_selection(tree, options, |_| true)
    }

    /// Audit logical nodes before translating them to linked store paths.
    /// Keep a restricted empty install distinct from an absent filter.
    pub fn for_install(arb: &crate::Arborist, tree: &'a Tree, options: AuditOptions<'a>) -> Self {
        Self::with_selection(Some(tree), options, |loc| !arb.outside_selection(loc))
    }

    /// Apply a location predicate before constructing the bulk request.
    /// Unlike an empty filter_set, an empty workspace must select no packages.
    pub fn with_selection(
        tree: Option<&'a Tree>,
        options: AuditOptions<'a>,
        selected: impl Fn(&str) -> bool,
    ) -> Self {
        let inventory = || tree.into_iter().flat_map(|t| t.inventory.iter());
        let filter: HashSet<_> = options.filter_set.iter().copied().collect();
        let mut packages: BTreeMap<_, Vec<_>> = BTreeMap::new();
        let targets: HashSet<_> = inventory()
            .filter_map(|(_, n)| n.target.as_deref())
            .collect();
        let mut dependencies = json!({"prod":0,"dev":0,"optional":0,"peer":0,"peerOptional":0,"total":tree.map_or(0,|t| t.inventory.iter().len().saturating_sub(1))});
        let omitted = |key: &str| options.omit.iter().any(|s| s == key);
        let omit = Flags {
            dev: omitted("dev"),
            optional: omitted("optional"),
            peer: omitted("peer"),
            ..Default::default()
        };
        for (location, node) in inventory() {
            let mut prod = true;
            for key in ["dev", "optional", "peer", "peerOptional"] {
                if node.package[key] == true {
                    dependencies[key] = json!(dependencies[key].as_u64().unwrap() + 1);
                    prod = false;
                }
            }
            if prod {
                dependencies["prod"] = json!(dependencies["prod"].as_u64().unwrap() + 1);
            }
            let flags = Flags {
                dev: node.package["dev"] == true,
                dev_optional: node.package["devOptional"] == true,
                peer: node.package["peer"] == true,
                optional: node.package["optional"] == true,
                ..Default::default()
            };
            if !selected(location)
                || tree.is_some_and(|graph| graph.should_omit_at(location, flags, omit))
                || (!filter.is_empty() && !filter.contains(location))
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
            tree,
            options,
            packages,
            dependencies,
        }
    }
    pub fn tree(&self) -> Option<&Tree> {
        self.tree
    }
    pub fn options(&self) -> AuditOptions<'_> {
        self.options
    }
    /// A skipped request has no response. Keep this separate from a
    /// successful empty registry response and from a failed transport.
    pub fn request<E>(
        &self,
        send: impl FnOnce(Payload<'_>) -> Result<Value, E>,
    ) -> Result<Option<Value>, E> {
        self.request_observed(send, |_| None, |_| {}).into_result()
    }

    pub fn request_observed<E>(
        &self,
        send: impl FnOnce(Payload<'_>) -> Result<Value, E>,
        body: impl FnOnce(&E) -> Option<&str>,
        mut observe: impl FnMut(AuditEvent<'_, E>),
    ) -> AuditRun<E> {
        let mut run = AuditRun {
            report: None,
            error: None,
        };
        if !self.options.enabled() {
            return run;
        }
        observe(AuditEvent::BulkRequest);
        if !self.packages.is_empty() {
            match send(self.prepare_bulk_data()) {
                Ok(data) => run.report = Some(data),
                Err(error) => {
                    observe(AuditEvent::Error(&error));
                    if let Some(message) = body(&error) {
                        observe(AuditEvent::ErrorBody(message));
                    }
                    run.error = Some(error);
                }
            }
        }
        run
    }
    pub fn prepare_bulk_data(&self) -> Payload<'_> {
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
        let summary = self.report_with_details(bulk, level, &[])?;
        Ok((summary.json, summary.failed))
    }

    /// Include known relationships and repair plans provided by the caller.
    /// The bulk endpoint alone supplies neither of these.
    pub fn report_with_details(
        &self,
        bulk: &Value,
        level: usize,
        details: &[PackageDetail<'_>],
    ) -> Result<AuditSummary, Error> {
        let invalid = || Error::new("EAUDIT", "Invalid registry advisory response");
        let data = bulk.as_object().ok_or_else(invalid)?;
        let mut counts = json!({"info":0,"low":0,"moderate":0,"high":0,"critical":0,"total":0});
        let mut entries = BTreeMap::new();
        let english = icu_collator::Collator::try_new(
            icu_locale_core::locale!("en").into(),
            Default::default(),
        )
        .expect("compiled English collation data");
        let mut fail = false;
        let opts = Options {
            loose: true,
            include_prerelease: true,
        };
        for (name, advisories) in data {
            let advisories = advisories.as_array().ok_or_else(invalid)?;
            // An older endpoint can include records excluded by the current
            // tree or filter. Never import their names into this report.
            let candidates = self
                .packages
                .get(name.as_str())
                .map(Vec::as_slice)
                .unwrap_or_default();
            let mut severity = 0;
            let mut direct = false;
            let mut nodes = BTreeSet::new();
            let mut ranges = BTreeSet::new();
            let mut via = Vec::new();
            for advisory in advisories {
                let spec = advisory["vulnerable_versions"]
                    .as_str()
                    .ok_or_else(invalid)?;
                let range = Range::parse_with(spec, opts).map_err(|_| invalid())?;
                let rank = LEVELS
                    .iter()
                    .position(|&s| advisory["severity"] == s)
                    .ok_or_else(invalid)?;
                let mut matches = false;
                for node in candidates {
                    let version = SemVer::parse_with(node.version.as_deref().unwrap(), opts)
                        .map_err(|_| invalid())?;
                    if range.test(&version) {
                        nodes.insert(node.location.as_str());
                        direct |= crate::vuln::direct(self.tree, node);
                        matches = true;
                    }
                }
                if !matches {
                    continue;
                }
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
            let range = ranges.into_iter().collect::<Vec<_>>().join(" || ");
            entries.insert(
                name.clone(),
                json!({
                    "name":name, "severity":key, "isDirect":direct, "via":via,
                    "effects":[], "range":range, "nodes":nodes, "fixAvailable":null
                }),
            );
        }
        let top_vulns = self.project(&mut entries, details)?;
        let mut vulnerabilities: Vec<_> = entries.into_iter().collect();
        for (_, entry) in &mut vulnerabilities {
            let key = entry["severity"].as_str().ok_or_else(invalid)?;
            let severity = LEVELS.iter().position(|s| *s == key).ok_or_else(invalid)?;
            counts[key] = json!(counts[key].as_u64().unwrap() + 1);
            fail |= severity >= level;
            for field in ["nodes", "effects"] {
                let values = entry[field].as_array_mut().ok_or_else(invalid)?;
                let string = Value::as_str;
                values.sort_by(|a, b| english.compare(string(a).unwrap(), string(b).unwrap()));
                values.dedup();
            }
            let via = entry["via"].as_array_mut().ok_or_else(invalid)?;
            via.sort_by(|a, b| english.compare(&source_label(a), &source_label(b)));
            via.dedup_by(|a, b| a.is_string() && a == b);
        }
        vulnerabilities.sort_by(|(a, _), (b, _)| english.compare(a, b));
        let vulnerabilities: serde_json::Map<_, _> = vulnerabilities.into_iter().collect();
        counts["total"] = json!(vulnerabilities.len());
        Ok(AuditSummary {
            json: json!({"auditReportVersion":2,"vulnerabilities":vulnerabilities,"metadata":{"vulnerabilities":counts,"dependencies":self.dependencies}}),
            failed: fail,
            level,
            top_vulns,
        })
    }
}

pub(crate) fn source_label(value: &Value) -> std::borrow::Cow<'_, str> {
    use std::borrow::Cow;

    match value.as_str().or_else(|| value["source"].as_str()) {
        Some(label) => Cow::Borrowed(label),
        None => Cow::Owned(value["source"].to_string()),
    }
}

/// Diagnostic for a repair skipped by the release-age policy. Callers pass
/// the cutoff as an ISO date, not an arbitrary package configuration value.
pub fn release_age_warning(name: &str, version: &str, cutoff: &str) -> String {
    let name = name.escape_default();
    let version = version.escape_default();
    let cutoff = cutoff.escape_default();
    format!(
        "A fix for {name} is available ({name}@{version}) but was published after the configured \
         release-age cutoff ({cutoff}), so {name} was left at a vulnerable version.\n\
         To install it, add \"{name}\" to min-release-age-exclude, or relax min-release-age or before."
    )
}

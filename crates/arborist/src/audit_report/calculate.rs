//! Resolve incoming advisory edges using registry version histories.
//! An absent packument represents a registry 404, not a transport failure.
use super::{AuditReport, AuditSummary, Error, PackageDetail, Repair, LEVELS};
use crate::vuln::Vuln;
use modpkg_node_semver::{simplify_with, Options, Range, SemVer};
use modpkg_npm_pick_manifest::{pick_manifest, Options as PickOptions};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

#[derive(Default)]
struct Record {
    locations: BTreeSet<String>,
    via: BTreeSet<String>,
    ranges: BTreeSet<String>,
    rank: usize,
    top: BTreeSet<String>,
    fix: Option<Value>,
}

impl Record {
    fn range(&self) -> String {
        self.ranges.iter().cloned().collect::<Vec<_>>().join(" || ")
    }

    fn vulnerability(&self, name: &str, pack: &Value) -> Vuln {
        let versions: Vec<_> = pack["versions"]
            .as_object()
            .into_iter()
            .flat_map(|map| map.keys())
            .collect();
        Vuln::new(name, json!({"versions":versions,"range":self.range()}))
    }

    fn blocked(&self, pack: &Value, before: i64) -> Option<Value> {
        for spec in &self.top {
            let parsed = modpkg_npm_package_arg::npa(spec, std::path::Path::new(".")).ok()?;
            let wanted = parsed.sub_spec.as_ref().map_or(spec, |sub| &sub.raw_spec);
            let mut options = PickOptions {
                avoid: Some(self.range()),
                ..Default::default()
            };
            let candidate = pick_manifest(pack, wanted, &options).ok()?;
            if candidate["_shouldAvoid"] == true {
                continue;
            }
            options.before = Some(before);
            if !pick_manifest(pack, wanted, &options).is_ok_and(|m| m["_shouldAvoid"] != true) {
                let date = chrono::DateTime::from_timestamp_millis(before)?
                    .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
                return Some(json!({"version":candidate["version"],"before":date}));
            }
        }
        None
    }

    fn repair(&self, name: &str, pack: &Value) -> Value {
        let vuln = self.vulnerability(name, pack);
        for spec in &self.top {
            if !vuln.test_spec(spec) {
                continue;
            }
            let Ok(parsed) = modpkg_npm_package_arg::npa(spec, std::path::Path::new(".")) else {
                return json!(false);
            };
            if parsed.registry != Some(true) {
                return json!(false);
            }
            let wanted = parsed.sub_spec.as_ref().map_or(spec, |sub| &sub.raw_spec);
            let options = PickOptions {
                avoid: Some(self.range()),
                avoid_strict: true,
                ..Default::default()
            };
            return match pick_manifest(pack, wanted, &options) {
                Ok(m) if m["version"].as_str().is_some_and(|v| !v.is_empty()) => json!({
                    "name":name,"version":m["version"],"isSemVerMajor":m["_isSemVerMajor"] == true
                }),
                _ => json!(false),
            };
        }
        json!(true)
    }
}

// A bundled child is shipped inside the parent's archive. A safe
// alternative on the registry cannot change that archive's contents.
fn depends_on_vulnerable(manifest: &Value, dep: &str, spec: &str, vuln: &Vuln) -> bool {
    let opts = Options {
        loose: true,
        include_prerelease: true,
    };
    let Ok(wanted) = Range::parse_with(spec, opts) else {
        return true;
    };
    let bundled = manifest["bundleDependencies"]
        .as_array()
        .is_some_and(|names| names.iter().any(|name| name == dep));
    if bundled {
        return Range::parse_with(vuln.range(), opts)
            .is_ok_and(|r| wanted.intersects_with(&r, opts));
    }
    vuln.test_spec(spec)
}

fn meta_range(parent: &Value, dependency: &str, vuln: &Vuln) -> String {
    let Some(releases) = parent["versions"].as_object() else {
        return String::new();
    };
    let versions: Vec<_> = releases.keys().map(String::as_str).collect();
    let affected: Vec<_> = releases
        .iter()
        .filter_map(|(version, manifest)| {
            ["dependencies", "optionalDependencies", "peerDependencies"]
                .iter()
                .find_map(|field| manifest[*field][dependency].as_str())
                .filter(|spec| depends_on_vulnerable(manifest, dependency, spec, vuln))
                .map(|_| version.as_str())
        })
        .collect();
    if affected.is_empty() {
        return String::new();
    }
    let opts = Options {
        loose: true,
        include_prerelease: true,
    };
    let raw = affected.join(" || ");
    simplify_with(&versions, raw.as_str(), opts).unwrap_or(raw)
}

impl AuditReport<'_> {
    pub fn calculate(
        &self,
        bulk: &Value,
        level: usize,
        packument: impl FnMut(&str) -> Result<Option<Value>, Error>,
    ) -> Result<AuditSummary, Error> {
        self.calculate_with_policy(bulk, level, packument, |_| None)
    }

    pub fn calculate_before(
        &self,
        bulk: &Value,
        level: usize,
        packument: impl FnMut(&str) -> Result<Option<Value>, Error>,
        before: i64,
    ) -> Result<AuditSummary, Error> {
        self.calculate_with_policy(bulk, level, packument, |_| Some(before))
    }

    pub fn calculate_with_policy(
        &self,
        bulk: &Value,
        level: usize,
        mut packument: impl FnMut(&str) -> Result<Option<Value>, Error>,
        before: impl Fn(&str) -> Option<i64>,
    ) -> Result<AuditSummary, Error> {
        let initial = self.report_with_details(bulk, level, &[])?;
        let Some(tree) = self.tree else {
            return Ok(initial);
        };
        let mut pending = VecDeque::new();
        let mut records = BTreeMap::<String, Record>::new();
        let mut packs: BTreeMap<String, Value> = BTreeMap::new();
        let mut order = Vec::new();
        let entries = &initial.json["vulnerabilities"];
        for (name, entry) in entries.as_object().unwrap() {
            let record = records.entry(name.clone()).or_default();
            record.rank = LEVELS.iter().position(|s| entry["severity"] == *s).unwrap();
            record
                .ranges
                .insert(entry["range"].as_str().unwrap().into());
            for loc in entry["nodes"].as_array().unwrap() {
                let location = loc.as_str().unwrap().to_owned();
                record.locations.insert(location.clone());
                pending.push_back((name.clone(), location));
            }
            packs.insert(name.clone(), packument(name)?.unwrap_or_default());
            order.push(name.clone());
        }
        // Track each edge even if different dependencies have identical
        // ranges. Only enqueue a node again when its severity increases.
        while let Some((name, location)) = pending.pop_front() {
            let node = tree.inventory.get(&location).unwrap();
            let vuln = records[&name].vulnerability(&name, &packs[&name]);
            let rank = records[&name].rank;
            for (from, key) in &node.edges_in {
                let Some(parent) = tree.inventory.get(from) else {
                    continue;
                };
                let Some(edge) = parent.edges_out.get(key) else {
                    continue;
                };
                if from.is_empty() || tree.is_workspace(parent) {
                    records
                        .get_mut(&name)
                        .unwrap()
                        .top
                        .insert(edge.spec.clone());
                    continue;
                }
                let dep = parent.package_name();
                if !self
                    .packages
                    .get(dep)
                    .is_some_and(|nodes| nodes.iter().any(|candidate| candidate.location == *from))
                    || (!vuln.test_spec(&edge.spec)
                        && node.package["inBundle"] != true
                        && node.package["bundled"] != true)
                {
                    continue;
                }
                if !packs.contains_key(dep) {
                    packs.insert(dep.to_owned(), packument(dep)?.unwrap_or_default());
                }
                let range = meta_range(&packs[dep], key, &vuln);
                // Old lockfiles may record the resolved version instead of
                // the actual dependency range. Prefer published metadata.
                if packs[dep]["versions"].get(parent.version()).is_some() {
                    let opts = Options {
                        loose: true,
                        include_prerelease: true,
                    };
                    let version = parent.version();
                    if range.is_empty()
                        || !Range::parse_with(&range, opts).is_ok_and(|r| {
                            SemVer::parse_with(version, opts).is_ok_and(|v| r.test(&v))
                        })
                    {
                        continue;
                    }
                }
                if !records.contains_key(dep) {
                    order.push(dep.to_owned());
                }
                let record = records.entry(dep.to_owned()).or_default();
                record.via.insert(name.clone());
                record.ranges.insert(range);
                if record.locations.insert(from.clone()) || record.rank < rank {
                    record.rank = record.rank.max(rank);
                    pending.push_back((dep.to_owned(), from.clone()));
                }
            }
        }

        // Simplify the union only after all contributing paths are known.
        for (name, record) in &mut records {
            if packs[name]["versions"]
                .as_object()
                .is_some_and(|v| !v.is_empty())
            {
                let mut vuln = record.vulnerability(name, &packs[name]);
                record.ranges = BTreeSet::from([vuln.simple_range().to_owned()]);
            }
        }
        let mut graph = crate::vuln::VulnGraph::default();
        let mut top = BTreeSet::new();
        let mut blocked = BTreeMap::new();
        for (name, record) in &records {
            graph.insert(record.vulnerability(name, &packs[name]));
            let fix = record.repair(name, &packs[name]);
            if !record.top.is_empty() && fix != true {
                top.insert(name.clone());
            } else if let Some(reason) = before(name).and_then(|t| record.blocked(&packs[name], t))
            {
                blocked.insert(name.clone(), reason);
            }
            graph.set_fix(name, fix);
        }
        for (name, record) in &records {
            for dep in &record.via {
                graph.add_via(name, dep);
            }
        }
        for (name, record) in &mut records {
            record.fix = Some(graph.get_mut(name).unwrap().fix_available().clone());
        }
        let mut details = Vec::new();
        let lists: Vec<_> = order
            .iter()
            .map(|name| {
                let r = &records[name];
                let nodes: Vec<_> = r.locations.iter().map(String::as_str).collect();
                let via: Vec<_> = r.via.iter().map(String::as_str).collect();
                (name, nodes, via, r.range())
            })
            .collect();
        for (name, locations, via, range) in &lists {
            let r = &records[*name];
            let fix = r.fix.as_ref().unwrap();
            let repair = match fix.as_bool() {
                Some(v) => Repair::Available(v),
                None => Repair::Update {
                    name: fix["name"].as_str().unwrap_or(name),
                    version: fix["version"].as_str().unwrap_or_default(),
                    major: fix["isSemVerMajor"] == true,
                },
            };
            details.push(PackageDetail {
                name,
                locations,
                via,
                range,
                severity: LEVELS[r.rank],
                repair,
            });
        }
        let mut summary = self.report_with_details(bulk, level, &details)?;
        summary.top_vulns = top;
        for (name, record) in records {
            if let Some(entry) = summary.json["vulnerabilities"].get_mut(&name) {
                entry["range"] = json!(record.range());
                if let Some(reason) = blocked.remove(&name) {
                    entry["fixBlockedByReleaseAge"] = reason;
                }
            }
        }
        Ok(summary)
    }
}

// npm's metavuln-calculator passes its prerelease policy to semver.intersects
// for a bundled dependency; the class-level default is not used here.
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_advisory_uses_explicit_prerelease_intersection_policy() {
        let manifest = json!({"bundleDependencies": ["dep"]});
        let affected = Vuln::new("dep", json!({"range": "<0.0.0"}));
        assert!(depends_on_vulnerable(
            &manifest,
            "dep",
            ">=0.0.0-alpha",
            &affected
        ));
        assert!(!depends_on_vulnerable(
            &manifest, "dep", ">=1.0.0", &affected
        ));
    }
}

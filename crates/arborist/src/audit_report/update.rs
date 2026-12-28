//! Queue direct project repairs from a caller-supplied advisory plan.
//! As with build_ideal_tree_at, this builds a graph without writing it to disk.
use crate::{Arborist, Edge, Error, Tree};
use modpkg_node_semver::{Range, SemVer};
use modpkg_npm_pick_manifest::{pick_manifest, Options};
use serde_json::Value;

/// A direct dependency affected by an advisory or by its child dependency.
/// The report producer supplies advisory-safe versions. A release window
/// may restrict this list further. No registry versions are inferred here.
pub struct RootFix<'a> {
    pub name: &'a str,
    pub range: &'a str,
    pub eligible: &'a [&'a str],
}

/// The resolved release policy for this package, after applying exclusions.
/// The advisory producer supplies all candidate fixes, including newer ones.
pub struct ReleaseWindow<'a> {
    pub packument: &'a Value,
    /// Inclusive Unix millisecond timestamp.
    pub before: i64,
}

impl ReleaseWindow<'_> {
    /// Explain a release window's effect on an already supplied repair plan.
    /// A usable in-range alternative means the update is not blocked.
    pub fn fix_blocked_by_release_age(
        &self,
        edge: &Edge,
        fix: &RootFix<'_>,
        excluded: &[String],
    ) -> Result<Option<String>, Error> {
        let invalid = || Error::new("EAUDIT", "Invalid release policy input");
        let requested = modpkg_npm_package_arg::resolve(
            Some(&edge.name),
            &edge.spec,
            std::path::Path::new("."),
        )
        .map_err(|_| invalid())?;
        let target = requested.sub_spec.as_deref().unwrap_or(&requested);
        if target.registry != Some(true)
            || target.name.as_deref() != Some(fix.name)
            || excluded.iter().any(|name| name == fix.name)
        {
            return Ok(None);
        }
        let range = Range::parse(&target.raw_spec).map_err(|_| invalid())?;
        let mut blocked = None;
        for value in fix.eligible {
            let candidate = SemVer::parse(value).map_err(|_| invalid())?;
            if !range.test(&candidate) {
                continue;
            }
            if !self.blocked(fix.name, value)? {
                return Ok(None);
            }
            blocked = blocked.max(Some(candidate));
        }
        Ok(blocked.map(|version| version.to_string()))
    }

    fn blocked(&self, name: &str, version: &str) -> Result<bool, Error> {
        let invalid = || Error::new("EAUDIT", "Invalid repair metadata");
        let manifest = &self.packument["versions"][version];
        if self.packument["name"] != name
            || manifest["name"] != name
            || manifest["version"] != version
        {
            return Err(invalid());
        }
        let options = Options {
            before: Some(self.before),
            ..Options::default()
        };
        match pick_manifest(self.packument, version, &options) {
            Ok(_) => Ok(false),
            Err(err) if err.code == "ETARGET" => {
                // Only blame age if removing that constraint alone permits
                // the exact fix. Malformed dates or registry policy can also
                // make an otherwise valid semver candidate unavailable.
                pick_manifest(self.packument, version, &Options::default())
                    .map(|_| true)
                    .map_err(|_| invalid())
            }
            Err(_) => Err(invalid()),
        }
    }
}

impl Arborist {
    /// Rebuild a direct production edge, letting normal placement resolve
    /// changes in its outgoing dependencies. Force permits widening a pin
    /// within the current compatible release line, never a major upgrade.
    pub fn build_audit_update(
        &self,
        lock: &Tree,
        fix: RootFix<'_>,
        force: bool,
        fetch: impl FnMut(&Edge) -> Result<Value, Error>,
        warn: impl FnMut(&str, &str),
    ) -> Result<Tree, Error> {
        self.build_audit_update_with_window(lock, fix, force, None, fetch, warn)
    }

    /// Apply npm's inclusive publication cutoff before fetching an update.
    /// Force relaxes a project pin but cannot override the release window.
    pub fn build_audit_update_with_window(
        &self,
        lock: &Tree,
        fix: RootFix<'_>,
        force: bool,
        window: Option<ReleaseWindow<'_>>,
        mut fetch: impl FnMut(&Edge) -> Result<Value, Error>,
        mut warn: impl FnMut(&str, &str),
    ) -> Result<Tree, Error> {
        let invalid = || Error::new("EAUDIT", "Invalid direct dependency repair");
        let project = lock.root().ok_or_else(invalid)?;
        if !project.edges_out.contains_key(fix.name)
            && force
            && fix.eligible.is_empty()
            && modpkg_validate_npm_package_name::validate(fix.name).valid_for_old_packages
        {
            // A linked project owns its own dependency declarations. Rebuild
            // the graph normally, but never redirect a repair to the root.
            let mut linked = indexmap::IndexSet::new();
            for edge in project.edges_out.values() {
                if edge.workspace() || !lock.edge_valid(edge) {
                    continue;
                }
                let Some(target) = edge
                    .to
                    .as_deref()
                    .and_then(|to| lock.inventory.get(to))
                    .and_then(|link| link.target.as_deref())
                    .and_then(|path| lock.inventory.get(path))
                else {
                    continue;
                };
                if !lock.is_workspace(target)
                    && target
                        .edges_out
                        .get(fix.name)
                        .is_some_and(|dep| lock.edge_valid(dep))
                {
                    linked.insert(target.location.as_str());
                }
            }
            if linked.is_empty() {
                return Err(invalid());
            }
            let root = project.package.clone();
            let mut tree = self.build_ideal_tree_at(root, Some(lock), &[], fetch)?;
            for path in linked {
                self.hoist_linked_pins(&mut tree, path)?;
                let name = fix.name;
                let range = fix.range.escape_default();
                let path = path.escape_default();
                let message = format!(
                    "Manual fix required in linked project at ./{path} for {name}@{range}.\n\
                     'cd ./{path}' and run 'npm audit' for details."
                );
                warn("audit", &message);
            }
            return Ok(tree);
        }
        let request = project.edges_out.get(fix.name).ok_or_else(invalid)?;
        let location = request.to.as_deref().ok_or_else(invalid)?;
        let node = lock.inventory.get(location).ok_or_else(invalid)?;
        let mut root = project.package.clone();
        if !modpkg_validate_npm_package_name::validate(fix.name).valid_for_old_packages
            || node.target.is_some()
            || node.package_name() != fix.name
            || root["dependencies"][fix.name] != request.spec
            || !lock.edge_valid(request)
        {
            return Err(invalid());
        }
        let current = SemVer::parse(node.version()).map_err(|_| invalid())?;
        let declared = Range::parse(&request.spec).map_err(|_| invalid())?;
        let compatible = Range::parse(&format!("^{current}")).map_err(|_| invalid())?;
        let mut best = None;
        let mut blocked = None;
        for value in fix.eligible {
            let candidate = SemVer::parse(value).map_err(|_| invalid())?;
            let in_range = declared.test(&candidate);
            if candidate <= current
                || !candidate.prerelease.is_empty()
                || !(in_range || force && compatible.test(&candidate))
            {
                continue;
            }
            if let Some(policy) = &window {
                if policy.blocked(fix.name, value)? {
                    blocked = blocked.max(Some((in_range, candidate, policy.before)));
                    continue;
                }
            }
            best = best.max(Some((in_range, candidate)));
        }
        let mut updates = Vec::new();
        let mut notice = None;
        let mut selected = None;
        if let Some((in_range, version)) = best {
            let version = version.to_string();
            if !in_range {
                root["dependencies"][fix.name] = version.clone().into();
                notice = Some(format!(
                    "Updating {} to {version}, which is outside your stated dependency range.",
                    fix.name
                ));
            }
            selected = Some(version);
            updates.push(fix.name.to_owned());
        } else if let Some((_, version, before)) = blocked {
            let cutoff = chrono::DateTime::from_timestamp_millis(before)
                .ok_or_else(invalid)?
                .date_naive()
                .to_string();
            notice = Some(super::release_age_warning(
                fix.name,
                &version.to_string(),
                &cutoff,
            ));
        } else if force && fix.eligible.is_empty() {
            let range = fix.range.escape_default();
            notice = Some(format!("No fix available for {}@{range}", fix.name));
        }
        let tree = self.build_ideal_tree_at(root, Some(lock), &updates, |edge| {
            if edge.from.is_empty() && edge.name == fix.name {
                if let Some(pin) = &selected {
                    let mut exact = edge.clone();
                    exact.spec.clone_from(pin);
                    exact.raw_spec.clone_from(pin);
                    let manifest = fetch(&exact)?;
                    if manifest["name"] != fix.name || manifest["version"] != *pin {
                        return Err(invalid());
                    }
                    return Ok(manifest);
                }
            }
            fetch(edge)
        })?;
        if let Some(pin) = selected {
            let installed = tree.inventory.get(location).ok_or_else(invalid)?;
            if installed.version() != pin {
                return Err(invalid());
            }
        }
        if let Some(message) = notice {
            warn("audit", &message);
        }
        Ok(tree)
    }
}

impl Arborist {
    /// Re-resolve an affected transitive package within its parents' declared
    /// ranges. Retire only the reported copies so a still-valid locked version
    /// cannot mask an older, unaffected candidate. The ideal-tree builder
    /// handles shared dependencies and pruning after replacement.
    pub fn build_audit_transitive_update(
        &self,
        lock: Tree,
        summary: &super::AuditSummary,
        name: &str,
        mut packument: impl FnMut(&str) -> Result<Value, Error>,
    ) -> Result<Tree, Error> {
        if summary.json["vulnerabilities"][name]["isDirect"] != false {
            return Err(Error::new("EAUDIT", "Expected a transitive repair"));
        }
        self.build_audit_updates_with(lock, summary, &[name], |edge, avoid| {
            let pack = packument(&edge.name)?;
            let policy = Options {
                avoid: avoid.map(str::to_owned),
                ..Default::default()
            };
            pick_manifest(&pack, &edge.spec, &policy).map_err(|e| Error::new(e.code, e.message))
        })
    }

    /// Resolve all reported branches in one ideal-tree pass, so nested
    /// consumers see changes in their siblings and stale children are pruned
    /// together. The caller applies archive identity and release policy.
    pub fn build_audit_updates_with(
        &self,
        mut lock: Tree,
        summary: &super::AuditSummary,
        names: &[&str],
        mut resolve: impl FnMut(&Edge, Option<&str>) -> Result<Value, Error>,
    ) -> Result<Tree, Error> {
        let invalid = || Error::new("EAUDIT", "Invalid dependency repair");
        let root = lock.root().ok_or_else(invalid)?;
        let project = root.package.clone();
        let mut affected = std::collections::BTreeMap::new();
        let mut retired = std::collections::BTreeSet::new();
        for &name in names {
            let record = &summary.json["vulnerabilities"][name];
            let raw = record["range"].as_str().ok_or_else(invalid)?;
            let range = Range::parse(raw).map_err(|_| invalid())?;
            let locations = record["nodes"].as_array().ok_or_else(invalid)?;
            let direct = record["isDirect"].as_bool().ok_or_else(invalid)?;
            if record["name"] != name || locations.is_empty() {
                return Err(invalid());
            }
            for location in locations {
                let key = location.as_str().ok_or_else(invalid)?;
                let node = lock.inventory.get(key).ok_or_else(invalid)?;
                let version = SemVer::parse(node.version()).map_err(|_| invalid())?;
                if !(key.starts_with("node_modules/") || key.contains("/node_modules/"))
                    || node.name != name
                    || node.package_name() != name
                    || node.target.is_some()
                    || crate::vuln::direct(Some(&lock), node) != direct
                    || node.package["inBundle"] == true
                    || !range.test(&version)
                {
                    return Err(invalid());
                }
                retired.insert(key);
            }
            affected.insert(name, (raw, range));
        }
        if retired.is_empty() {
            return Err(invalid());
        }
        for key in &retired {
            lock.inventory.delete(key);
        }
        lock.resolve_edges();
        let tree = self.build_ideal_tree_at(project, Some(&lock), &[], |edge| {
            let avoid = affected.get(edge.name.as_str()).map(|(raw, _)| *raw);
            let manifest = resolve(edge, avoid)?;
            if manifest["name"] != edge.name {
                return Err(invalid());
            }
            if let Some((_, range)) = affected.get(edge.name.as_str()) {
                let raw = manifest["version"].as_str().ok_or_else(invalid)?;
                let version = SemVer::parse(raw).map_err(|_| invalid())?;
                if range.test(&version) {
                    return Err(Error::new("EAUDIT", "No compatible repair"));
                }
            }
            Ok(manifest)
        })?;
        // Unselected workspaces may retain their own copy of the package.
        for (_, node) in tree.inventory.iter() {
            if !retired.contains(&node.location.as_str()) {
                continue;
            }
            let Some((_, range)) = affected.get(node.package_name()) else {
                continue;
            };
            let version = SemVer::parse(node.version()).map_err(|_| invalid())?;
            if range.test(&version) {
                return Err(Error::new("EAUDIT", "No compatible repair"));
            }
        }
        Ok(tree)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn invalid_release_data_is_not_an_age_warning() {
        for (name, time) in [("other", "2025-02-01"), ("pkg", "invalid")] {
            let packument = json!({
                "name":"pkg",
                "versions":{"1.0.1":{"name":name, "version":"1.0.1"}},
                "time":{"1.0.1":time}
            });
            let window = ReleaseWindow {
                packument: &packument,
                before: 0,
            };
            assert_eq!(window.blocked("pkg", "1.0.1").unwrap_err().code, "EAUDIT");
        }
    }
}

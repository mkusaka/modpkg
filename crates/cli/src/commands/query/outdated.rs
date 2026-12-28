//! Per-query package versions, shared across all workspaces and selectors.
use modpkg_arborist::{Error, Node, Tree};
use modpkg_config::{Config, typed_field::timestamp};
use modpkg_node_semver::{Range, SemVer, diff};
use modpkg_pacote::registry::{RegistryFetcher, pick_options};
use serde_json::Value;
use std::collections::HashMap;

#[derive(Default)]
pub(super) struct Releases {
    versions: HashMap<String, Vec<(SemVer, String)>>,
    // A packument is shared by name, but queryContext is attached only
    // to the particular nodes visited by an :outdated selector.
    visited: HashMap<String, Value>,
}

fn candidates(doc: &Value, cutoff: Option<i64>) -> Vec<(SemVer, String)> {
    let times = doc["time"].as_object();
    let mut versions = Vec::new();
    if let Some(entries) = doc["versions"].as_object() {
        for raw in entries.keys() {
            if let (Some(limit), Some(dates)) = (cutoff, times)
                && dates
                    .get(raw)
                    .and_then(Value::as_str)
                    .and_then(timestamp)
                    .is_none_or(|date| date > limit)
            {
                continue;
            }
            if let Ok(parsed) = SemVer::parse(raw) {
                versions.push((parsed, raw.clone()));
            }
        }
    }
    versions.sort_by(|a, b| a.0.cmp(&b.0));
    versions
}

// Format only locally reconstructed cache misses. Other errors can contain
// arbitrary registry response text, so keep the generic warning for them.
fn offline_miss(cfg: &Config, name: &str, error: &str) -> Option<String> {
    if !cfg.offline()
        || !error.starts_with("ENOTCACHED:")
        || !modpkg_validate_npm_package_name::validate(name).valid_for_old_packages
    {
        return None;
    }
    let url =
        modpkg_npm_registry_fetch::endpoint(cfg.registry_for(name), &name.replace('/', "%2f"))
            .ok()?;
    Some(format!(
        "could not retrieve packument for {name}: request to {url} failed: cache mode is 'only-if-cached' but no cached response is available."
    ))
}

impl Releases {
    pub(super) fn versions(&self, name: &str) -> Option<Vec<&str>> {
        self.versions
            .get(name)
            .map(|list| list.iter().map(|(_, raw)| raw.as_str()).collect())
    }

    pub(super) fn context(&self, node: &Node) -> Value {
        let Some(ranges) = self.visited.get(&node.location) else {
            return serde_json::json!({});
        };
        let Some(versions) = self.versions(&node.name) else {
            return serde_json::json!({});
        };
        let mut result = serde_json::json!({"versions":versions});
        if !ranges.is_null() {
            result["outdated"] = ranges.clone();
        }
        result
    }

    pub(super) fn matches(
        &mut self,
        tree: &Tree,
        node: &Node,
        kind: &str,
        cfg: &Config,
    ) -> Result<bool, Error> {
        self.lookup(tree, node, kind, cfg, |name, cutoff| {
            let mut fetch = RegistryFetcher::new(cfg, name, "*", None)?;
            fetch.packument().map(|doc| candidates(doc, cutoff))
        })
    }

    fn lookup(
        &mut self,
        tree: &Tree,
        node: &Node,
        kind: &str,
        cfg: &Config,
        load: impl FnOnce(&str, Option<i64>) -> Result<Vec<(SemVer, String)>, String>,
    ) -> Result<bool, Error> {
        let name = &node.name;
        let list = match self.versions.entry(name.clone()) {
            std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
            std::collections::hash_map::Entry::Vacant(entry) => {
                let opts = pick_options(cfg, name).map_err(|e| Error::new("EUSAGE", e))?;
                entry.insert(load(name, opts.before).unwrap_or_else(|error| {
                    let message = offline_miss(cfg, name, &error);
                    super::warning(
                        cfg,
                        message
                            .as_deref()
                            .unwrap_or("could not retrieve package metadata"),
                    );
                    Vec::new()
                }))
            }
        };
        let context = self.visited.entry(node.location.clone()).or_default();
        // outdatedPseudo populates queryContext before calling semver.gt.
        // With no eligible releases even an unversioned node is a nonmatch.
        if list.is_empty() {
            return Ok(false);
        }
        let version = node.version.as_deref().unwrap_or_default();
        let installed = SemVer::parse(version).map_err(|_| {
            let message = format!("Invalid Version: {version}");
            Error::new("EQUERYTARGET", message.trim_end())
        })?;
        if matches!(kind, "in-range" | "out-of-range") {
            let inside = kind == "in-range";
            let mut matches = Vec::new();
            // A shared package can satisfy one consumer and exceed another.
            // Keep context per location, even when the packument is shared.
            for (from, name) in &node.edges_in {
                let Some(edge) = tree.inventory.get(from).and_then(|n| n.edges_out.get(name))
                else {
                    continue;
                };
                let range = Range::parse(&edge.spec).ok();
                let versions = list
                    .iter()
                    .filter(|(version, _)| {
                        version > &installed
                            && range.as_ref().is_some_and(|r| r.test(version)) == inside
                    })
                    .map(|(_, raw)| raw)
                    .collect::<Vec<_>>();
                if !versions.is_empty() {
                    matches.push(serde_json::json!({"from":from,"versions":versions}));
                }
            }
            if matches.is_empty() {
                return Ok(false);
            }
            let key = if inside { "inRange" } else { "outOfRange" };
            context[key] = Value::Array(matches);
            return Ok(true);
        }
        if !matches!(kind, "any" | "major" | "minor" | "patch") {
            return Ok(false);
        }
        Ok(list.iter().any(|(parsed, raw)| {
            parsed > &installed
                && (kind == "any"
                    || diff(node.version.as_deref().unwrap_or_default(), raw)
                        .ok()
                        .flatten()
                        == Some(kind))
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use modpkg_arborist::{Arborist, Shrinkwrap};
    use serde_json::json;
    use std::collections::BTreeMap;

    fn query(exclude: &str) -> Vec<String> {
        let dir = tempfile::tempdir().unwrap();
        let yesterday = "2025-01-02T00:00:00.000Z";
        let today = "2025-01-03T00:00:00.000Z";
        let cli = BTreeMap::from([
            ("before".into(), yesterday.into()),
            ("min-release-age-exclude".into(), exclude.into()),
        ]);
        let cfg = Config::load_from(dir.path(), &BTreeMap::new(), &cli, None).unwrap();
        let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":{
            "":{"name":"project","version":"1.0.0"},
            "node_modules/abbrev":{"version":"1.1.1"},
            "node_modules/bar":{"version":"2.0.0"},
            "node_modules/baz":{"version":"1.0.0"},
            "node_modules/dash-separated-pkg":{"version":"1.0.0"},
            "node_modules/foo":{"version":"2.2.2"},
            "node_modules/foo/node_modules/bar":{"version":"1.4.0"},
            "node_modules/private":{"version":"1.0.0","private":true}
        }}))
        .unwrap();
        let tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
        let mut releases = Releases::default();
        let mut calls = std::collections::HashSet::new();
        let result = tree
            .query_with_outdated(":outdated", "", |node, kind| {
                releases.lookup(&tree, node, kind, &cfg, |name, cutoff| {
                    assert!(calls.insert(name.to_owned()));
                    let (old, new, date) = match name {
                        "abbrev" => ("1.1.1", "1.2.0", yesterday),
                        "bar" => ("1.4.0", "2.0.0", today),
                        "baz" => ("1.0.0", "1.0.1", yesterday),
                        "dash-separated-pkg" => ("1.0.0", "2.0.0", yesterday),
                        "foo" => return Err("unavailable".into()),
                        _ => panic!("unexpected package {name}"),
                    };
                    let mut doc = json!({
                        "versions":{(new):{},(old):{}},
                        "time":{(new):date,(old):"2025-01-01T00:00:00.000Z"}
                    });
                    if name == "baz" {
                        doc["time"].as_object_mut().unwrap().shift_remove(old);
                    }
                    Ok(candidates(&doc, cutoff))
                })
            })
            .unwrap();
        assert_eq!(calls.len(), 5);
        if exclude == "bar" {
            assert_eq!(releases.versions("bar").unwrap(), ["1.4.0", "2.0.0"]);
            assert_eq!(releases.versions("baz").unwrap(), ["1.0.1"]);
        }
        result.iter().map(|entry| entry.node.pkgid()).collect()
    }

    const EXPECTED: [&str; 4] = [
        "abbrev@1.1.1",
        "baz@1.0.0",
        "dash-separated-pkg@1.0.0",
        "bar@1.4.0",
    ];

    #[test]
    fn exact_name() {
        assert_eq!(query("bar"), EXPECTED);
        assert_eq!(query("other"), EXPECTED[..3]);
    }

    #[test]
    fn glob() {
        assert_eq!(query("b*"), EXPECTED);
    }

    // npm/cli workspaces/arborist/test/query-selector-all.js. Use the same
    // release dates at a fixed clock, including baz's undated old release.
    const YESTERDAY: &str = "2025-01-02T00:00:00.000Z";

    fn packument(name: &str, cutoff: Option<i64>) -> Result<Vec<(SemVer, String)>, String> {
        let today = "2025-01-03T00:00:00.000Z";
        let old = "2025-01-01T00:00:00.000Z";
        let time = match name {
            "a" | "b" | "c" | "lorem" | "recur" | "sive" => json!({"1.0.0":today}),
            "abbrev" => json!({"1.1.1":old,"1.2.0":YESTERDAY}),
            "bar" => json!({"1.4.0":old,"2.0.0":today}),
            "baz" => json!({"1.0.1":YESTERDAY}),
            "dash-separated-pkg" => json!({"1.0.0":old,"2.0.0":YESTERDAY}),
            "dasher" => json!({"2.0.0":today}),
            "foo" => json!({"2.2.2":today}),
            "moo" => json!({"3.0.0":today}),
            _ => return Err("no registry response".into()),
        };
        let mut versions = json!({});
        for version in time.as_object().unwrap().keys() {
            versions[version.as_str()] = json!({});
        }
        if name == "baz" {
            versions["1.0.0"] = json!({});
        }
        Ok(candidates(
            &json!({"time":time,"versions":versions}),
            cutoff,
        ))
    }

    #[test]
    fn outdated_matrix() {
        let fixture: Value = serde_json::from_str(include_str!(
            "../../../../arborist/tests/fixtures/query-matrix.json"
        ))
        .unwrap();
        let lock = Shrinkwrap::from_json(json!({
            "lockfileVersion":3,
            "packages":fixture["packages"]
        }))
        .unwrap();
        let tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let mut cases = std::collections::HashSet::new();
        for row in fixture["queries"].as_array().unwrap() {
            let selector = row[0].as_str().unwrap();
            if !selector.starts_with(":outdated") {
                continue;
            }
            let before = row[2].as_str();
            assert!(cases.insert((selector, before)));
            let mut options = BTreeMap::new();
            if let Some(day) = before {
                assert_eq!(day, "yesterday");
                options.insert("before".into(), YESTERDAY.into());
            }
            let cfg = Config::load_from(dir.path(), &BTreeMap::new(), &options, None).unwrap();
            let mut releases = Releases::default();
            let mut fetched = std::collections::HashSet::new();
            let results = tree
                .query_with_outdated(selector, "", |node, kind| {
                    releases.lookup(&tree, node, kind, &cfg, |name, cutoff| {
                        assert!(fetched.insert(name.to_owned()));
                        packument(name, cutoff)
                    })
                })
                .unwrap();
            assert!(fetched.contains("@npmcli/abbrev"));
            let mut ids = Vec::new();
            for item in results {
                let id = item.node.pkgid();
                if !ids.contains(&id) {
                    ids.push(id);
                }
                let context = releases.context(&item.node);
                if selector == ":outdated(in-range)" && item.node.name == "abbrev" {
                    assert_eq!(
                        context["outdated"]["inRange"],
                        json!([{"from":"","versions":["1.2.0"]}])
                    );
                }
                if selector == ":outdated(out-of-range)" && item.node.name == "bar" {
                    assert_eq!(
                        context["outdated"]["outOfRange"],
                        json!([{"from":"node_modules/foo","versions":["2.0.0"]}])
                    );
                }
            }
            assert_eq!(json!(ids), row[1], "{selector} before {before:?}");
        }
        assert_eq!(cases.len(), 16);
    }
}

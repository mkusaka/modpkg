//! Per-query package versions, shared across all workspaces and selectors.
use modpkg_arborist::{Error, Node};
use modpkg_config::{Config, typed_field::timestamp};
use modpkg_node_semver::{SemVer, diff};
use modpkg_pacote::registry::{RegistryFetcher, pick_options};
use serde_json::Value;
use std::collections::HashMap;

#[derive(Default)]
pub(super) struct Releases(HashMap<String, Vec<(SemVer, String)>>);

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

impl Releases {
    pub(super) fn versions(&self, name: &str) -> Option<Vec<&str>> {
        self.0
            .get(name)
            .map(|list| list.iter().map(|(_, raw)| raw.as_str()).collect())
    }

    pub(super) fn matches(&mut self, node: &Node, kind: &str, cfg: &Config) -> Result<bool, Error> {
        self.lookup(node, kind, cfg, |name, cutoff| {
            let mut fetch = RegistryFetcher::new(cfg, name, "*", None)?;
            fetch.packument().map(|doc| candidates(doc, cutoff))
        })
    }

    fn lookup(
        &mut self,
        node: &Node,
        kind: &str,
        cfg: &Config,
        load: impl FnOnce(&str, Option<i64>) -> Result<Vec<(SemVer, String)>, String>,
    ) -> Result<bool, Error> {
        if !matches!(kind, "" | "any" | "major" | "minor" | "patch") {
            return Err(Error::new("EQUERYNOPSEUDO", "unsupported outdated kind"));
        }
        let Ok(installed) = SemVer::parse(node.version.as_deref().unwrap_or_default()) else {
            return Ok(false);
        };
        let name = &node.name;
        let list = match self.0.entry(name.clone()) {
            std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
            std::collections::hash_map::Entry::Vacant(entry) => {
                let opts = pick_options(cfg, name).map_err(|e| Error::new("EUSAGE", e))?;
                entry.insert(load(name, opts.before).unwrap_or_else(|_| {
                    eprintln!("mod warn query could not retrieve package metadata");
                    Vec::new()
                }))
            }
        };
        Ok(list.iter().any(|(parsed, raw)| {
            parsed > &installed
                && (matches!(kind, "" | "any")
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
                releases.lookup(node, kind, &cfg, |name, cutoff| {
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
}

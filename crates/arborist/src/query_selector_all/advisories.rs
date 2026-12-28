//! The :vuln pseudo from query-selector-all.js and @npmcli/query's fixupVuln.
use super::parser::{compound, split, unquote};
use super::{Query, Set};
use crate::{Error, Node};
use serde_json::Value;
use std::collections::BTreeMap;

#[derive(Default)]
struct Filter {
    severity: Vec<String>,
    cwe: Vec<String>,
}

impl Filter {
    fn parse(branch: &str) -> Result<Self, Error> {
        let mut filter = Self::default();
        for token in compound(branch)? {
            let attr = token
                .strip_prefix('[')
                .and_then(|s| s.strip_suffix(']'))
                .ok_or_else(|| Error::new("EQUERYATTR", token))?;
            let (name, value) = attr.split_once('=').unwrap_or((attr, "*"));
            match name.trim() {
                "severity" => filter.severity.push(unquote(value)),
                "cwe" => filter.cwe.push(unquote(value)),
                _ => return Err(Error::new("EQUERYATTR", token)),
            }
        }
        Ok(filter)
    }

    fn matches(&self, advisory: &Value) -> bool {
        if !self.severity.is_empty()
            && !self
                .severity
                .iter()
                .any(|s| s == "*" || advisory["severity"] == s.as_str())
        {
            return false;
        }
        if self.cwe.is_empty() {
            return true;
        }
        let Some(codes) = advisory["cwe"].as_array() else {
            return false;
        };
        if self.cwe.iter().any(|c| c == "*") {
            return !codes.is_empty();
        }
        self.cwe.iter().all(|suffix| {
            let code = format!("CWE-{suffix}");
            codes.iter().any(|c| c == code.as_str())
        })
    }
}

pub(super) struct Advisories<'a> {
    pub fetch: &'a mut dyn FnMut(&Value) -> Result<Value, Error>,
    pub cache: Option<Value>,
    pub context: BTreeMap<usize, Value>,
}

impl Advisories<'_> {
    pub fn filter(
        &mut self,
        query: &Query<'_>,
        current: &mut Set,
        args: &str,
    ) -> Result<(), Error> {
        let mut filters = Vec::new();
        if !args.is_empty() {
            for branch in split(args)? {
                filters.push(Filter::parse(branch)?);
            }
        }
        if current.is_empty() {
            return Ok(());
        }
        if self.cache.is_none() {
            let mut packages = BTreeMap::<&str, Vec<&str>>::new();
            for &i in current.iter() {
                let node = &query.items[i].node;
                if i == query.root || super::attribute::truthy(&node.package["private"]) {
                    continue;
                }
                if let Some(version) = node.version.as_deref() {
                    let versions = packages.entry(&node.name).or_default();
                    if !versions.contains(&version) {
                        versions.push(version);
                    }
                }
            }
            let body = serde_json::json!(packages);
            self.cache = Some((self.fetch)(&body)?);
        }
        let data = self.cache.as_ref().expect("loaded advisories");
        current.retain(|i| {
            let matches = matching(&query.items[*i].node, data, &filters);
            if matches.is_empty() {
                return false;
            }
            self.context.insert(*i, Value::Array(matches));
            true
        });
        Ok(())
    }
}

fn matching(node: &Node, data: &Value, filters: &[Filter]) -> Vec<Value> {
    let Some(entries) = data[&node.name].as_array() else {
        return Vec::new();
    };
    let Some(version) = node.version.as_deref() else {
        return Vec::new();
    };
    entries
        .iter()
        .filter(|entry| {
            let Some(range) = entry["vulnerable_versions"].as_str() else {
                return false;
            };
            modpkg_node_semver::intersects(range, version).unwrap_or(false)
                && (filters.is_empty() || filters.iter().any(|f| f.matches(entry)))
        })
        .cloned()
        .collect()
}

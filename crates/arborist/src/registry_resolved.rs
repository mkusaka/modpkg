//! npm/cli workspaces/arborist/lib/{registry-resolved,registry-package-name}.js.
use crate::{Node, Tree};
use modpkg_npm_package_arg::{resolve, Kind};
use std::{collections::BTreeSet, path::Path};
use url::{Position, Url};

fn contains(path: &str, prefix: &str) -> bool {
    path == prefix
        || path
            .strip_prefix(prefix)
            .is_some_and(|tail| tail.starts_with('/'))
}
fn parse(raw: &str) -> Option<Url> {
    let url = Url::parse(raw).ok()?;
    (matches!(url.scheme(), "https" | "http")
        && url.username().is_empty()
        && url.password().is_none()
        && url.query().is_none()
        && url.fragment().is_none()
        && !raw.contains('\\')
        && !raw.chars().any(char::is_control))
    .then_some(url)
}

/// Rewrite only the fetch target. The stored lockfile keeps its original URL.
pub fn registry_resolved(raw: &str, registry: &str, replace: &str) -> Option<String> {
    if raw.starts_with("file:") || raw.starts_with("git+") {
        return Some(raw.into());
    }
    let source = parse(raw)?;
    let mut target = parse(registry)?;
    let replace = match replace {
        "" | "npmjs" => "registry.npmjs.org",
        value => value,
    };
    let match_url = if replace.contains("://") {
        Some(parse(replace)?)
    } else {
        None
    };
    let host_matches = if let Some(url) = &match_url {
        url[Position::BeforeHost..Position::AfterPort]
            == source[Position::BeforeHost..Position::AfterPort]
    } else {
        replace == "always" || source.host_str() == Some(replace)
    };
    let prefix = match_url
        .as_ref()
        .map_or("", |u| u.path().trim_end_matches('/'));
    if replace == "never" || !host_matches || !contains(source.path(), prefix) {
        return Some(raw.into());
    }
    let base = target.path().trim_end_matches('/');
    let path = if !prefix.is_empty() {
        format!("{base}{}", &source.path()[prefix.len()..])
    } else if !base.is_empty() && !contains(source.path(), base) {
        format!("{base}{}", source.path())
    } else {
        source.path().into()
    };
    target.set_path(&path);
    Some(target.into())
}

impl Tree {
    /// Use trusted dependency names, never a tarball's self-reported package name.
    pub fn registry_package_names(&self, node: &Node) -> Vec<String> {
        let (mut roots, mut names, mut peers, mut aliases) = (
            BTreeSet::new(),
            BTreeSet::new(),
            BTreeSet::new(),
            BTreeSet::new(),
        );
        for (location, key) in &node.edges_in {
            let Some(source) = self.inventory.get(location) else {
                return vec![];
            };
            let Some(edge) = source.edges_out.get(key) else {
                return vec![];
            };
            if !self.edge_valid(edge) {
                continue;
            }
            let requested = if edge.override_key.is_some() && !node.dep_valid(&edge.spec) {
                &edge.raw_spec
            } else {
                &edge.spec
            };
            let Ok(spec) = resolve(Some(key), requested, Path::new(".")) else {
                return vec![];
            };
            if spec.registry != Some(true) {
                return vec![];
            }
            let alias = spec.kind == Kind::Alias;
            let Some(name) = spec.sub_spec.as_deref().unwrap_or(&spec).name.as_ref() else {
                return vec![];
            };
            if alias {
                aliases.insert(name.clone());
            }
            if edge.peer() && !alias {
                peers.insert(name.clone());
            } else {
                names.insert(name.clone());
                if source.is_top() {
                    roots.insert(name.clone());
                }
            }
        }
        let mut chosen = if !roots.is_empty() {
            roots
        } else if !names.is_empty() {
            names
        } else {
            peers
        };
        chosen.extend(aliases);
        chosen.into_iter().collect()
    }
    pub(crate) fn carry_registry_names(&mut self) {
        let trusted: Vec<_> = self
            .inventory
            .iter()
            .filter(|(_, n)| {
                n.package["resolved"]
                    .as_str()
                    .is_some_and(|s| s.starts_with("http"))
                    || (!n.is_top()
                        && n.target.is_none()
                        && n.package.get("resolved").is_none()
                        && !self.is_archive_member(n))
            })
            .map(|(location, node)| (location.to_owned(), self.registry_package_names(node)))
            .collect();
        for (location, names) in trusted {
            self.inventory.nodes[&location].registry_names = names;
        }
    }
}

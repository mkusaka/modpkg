//! Registry, alias, and remote cases from lib/dep-valid.js.
use crate::{Edge, Node, Tree};
use modpkg_node_semver::{Options, Range, SemVer};

use modpkg_npm_package_arg::{resolve, Kind, PackageSpec};
use std::path::Path;

fn satisfies(version: Option<&str>, spec: &str) -> bool {
    let opts = Options {
        loose: true,
        ..Options::default()
    };
    let Some(version) = version.and_then(|v| SemVer::parse_with(v, opts).ok()) else {
        return false;
    };
    Range::parse_with(spec, opts).is_ok_and(|r| r.test(&version))
}

impl Node {
    pub fn dep_valid(&self, requested: &str) -> bool {
        let base = Path::new(".");
        let spec = if requested.is_empty() { "*" } else { requested };
        resolve(Some(&self.name), spec, base).is_ok_and(|parsed| self.valid_spec(&parsed))
    }
    fn valid_spec(&self, spec: &PackageSpec) -> bool {
        let resolved = self.package["resolved"].as_str();
        let fetch = spec.fetch_spec.as_deref();
        match spec.kind {
            Kind::Version | Kind::Range => {
                fetch.is_some_and(|s| s == "*" || satisfies(self.version.as_deref(), s))
            }
            Kind::Remote => resolved.is_some() && resolved == fetch,
            Kind::Tag => resolved
                .is_some_and(|url| url.starts_with("https://") || url.starts_with("http://")),
            Kind::Alias => spec
                .sub_spec
                .as_deref()
                .is_some_and(|sub| self.valid_spec(sub)),
            Kind::Directory => self
                .target
                .as_deref()
                .is_some_and(|t| Some(t) == spec.raw_spec.strip_prefix("file:")),
            Kind::File => resolved.is_some() && resolved == spec.save_spec.as_deref(),
            Kind::Git => {
                let Some(repo) = resolved.and_then(|s| resolve(None, s, Path::new(".")).ok())
                else {
                    return false;
                };
                if repo.kind != Kind::Git
                    || repo.fetch_spec.is_none()
                    || repo.fetch_spec != spec.fetch_spec
                {
                    return false;
                }
                if let Some(commit) = &spec.git_committish {
                    if (40..=64).contains(&commit.len())
                        && commit.bytes().all(|c| c.is_ascii_hexdigit())
                        && spec.git_committish != repo.git_committish
                    {
                        return false;
                    }
                }
                spec.git_range
                    .as_deref()
                    .is_none_or(|range| satisfies(self.version.as_deref(), range))
            }
        }
    }
}
impl Tree {
    pub fn edge_valid(&self, edge: &Edge) -> bool {
        let Some(target) = edge.to.as_deref().and_then(|to| self.inventory.get(to)) else {
            return edge.optional();
        };
        let Some(source) = self.inventory.get(&edge.from) else {
            return false;
        };
        if edge.peer()
            && !source.is_top()
            && target.location == format!("{}/node_modules/{}", source.location, edge.name)
        {
            return false;
        }
        if edge.from.is_empty()
            && !crate::arborist::local::is_tarball(&edge.spec)
            && (edge.spec.starts_with("file:") || edge.spec.starts_with("./"))
        {
            let spec = edge.spec.strip_prefix("file:").unwrap_or(&edge.spec);
            return target.target.as_deref()
                == Some(spec.trim_start_matches("./").trim_end_matches('/'));
        }
        if edge.kind == crate::EdgeType::Workspace {
            return target.target.as_deref() == edge.spec.strip_prefix("file:");
        }
        target.dep_valid(&edge.spec)
            || edge
                .override_key
                .as_deref()
                .is_some_and(|key| target.dep_valid(&edge.raw_spec) && !target.dep_valid(key))
            || source.package["acceptDependencies"][&edge.name]
                .as_str()
                .is_some_and(|alt| target.dep_valid(alt))
    }
}

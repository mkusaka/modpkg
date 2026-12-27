//! Registry, alias, and remote cases from lib/dep-valid.js.
use crate::{Edge, Node, Tree};
use modpkg_node_semver::{Options, Range, SemVer};

use modpkg_npm_package_arg::{resolve, Kind, PackageSpec};
use std::path::Path;

fn git_origin(spec: &PackageSpec) -> Option<String> {
    match modpkg_hosted_git_info::from_url(&spec.raw_spec) {
        Some(host) => host
            .auth
            .is_none()
            .then(|| host.render("https", true, true)),
        None => spec.fetch_spec.clone(),
    }
}

impl Edge {
    /// Arbitrary remote tarballs require an explicit project declaration;
    /// registry-generated tarball URLs are handled by the registry client.
    pub(crate) fn check_remote(&self) -> Result<(), crate::Error> {
        if (!self.from.is_empty() || self.spec != self.raw_spec)
            && resolve(Some(&self.name), &self.spec, Path::new("."))
                .is_ok_and(|spec| spec.kind == Kind::Remote)
        {
            return Err(crate::Error::new(
                "EALLOWREMOTE",
                "Remote tarballs require an explicit root dependency",
            ));
        }
        Ok(())
    }
}

pub(crate) fn is_git(spec: &str) -> bool {
    resolve(None, spec, Path::new(".")).is_ok_and(|arg| arg.kind == Kind::Git)
}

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
                    || spec.git_subdir.is_some()
                    || repo.git_subdir.is_some()
                    || git_origin(&repo).is_none()
                    || git_origin(&repo) != git_origin(spec)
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
    // A resolved SHA cannot tell us which branch or tag was originally
    // requested. Compare the requesting node's recorded git committish.
    pub(crate) fn changed_git_ref(&self, edge: &Edge, target: &Node) -> bool {
        if !target.locked_git {
            return false;
        }
        let Some(old) = self
            .original
            .as_ref()
            .and_then(|lock| lock.packages.get(&edge.from))
        else {
            return false;
        };
        let Some(previous) = [
            "dependencies",
            "optionalDependencies",
            "devDependencies",
            "peerDependencies",
        ]
        .iter()
        .find_map(|section| old[section][&edge.name].as_str().filter(|s| !s.is_empty())) else {
            return false;
        };
        if previous == edge.spec {
            return false;
        }
        let parse = |s: &str| {
            resolve(Some(&edge.name), s, Path::new("."))
                .ok()
                .filter(|v| v.kind == Kind::Git)
        };
        let (Some(before), Some(after)) = (parse(previous), parse(&edge.spec)) else {
            return false;
        };
        let requested = after.git_committish.as_deref().unwrap_or_default();
        after.git_range.is_none()
            && !((40..=64).contains(&requested.len())
                && requested.bytes().all(|c| c.is_ascii_hexdigit()))
            && before.git_committish.as_deref().unwrap_or_default() != requested
    }

    pub fn edge_valid(&self, edge: &Edge) -> bool {
        let Some(target) = edge.to.as_deref().and_then(|to| self.inventory.get(to)) else {
            return edge.optional();
        };
        let Some(source) = self.inventory.get(&edge.from) else {
            return false;
        };
        if self.changed_git_ref(edge, target) {
            return false;
        }
        if edge.peer()
            && !source.is_top()
            && target.location == format!("{}/node_modules/{}", source.location, edge.name)
        {
            return false;
        }
        if target.target.as_deref() == Some("") {
            if edge.kind == crate::EdgeType::Workspace {
                return edge.from.is_empty()
                    && edge.spec == "file:"
                    && source.package_name() == edge.name;
            }
            return source.is_top()
                && edge.spec == edge.raw_spec
                && crate::arborist::local::workspace_root_spec(&source.location, &edge.spec)
                && self.root().is_some_and(|root| {
                    root.package_name() == edge.name
                        && root.edges_out.values().any(|member| {
                            member.kind == crate::EdgeType::Workspace
                                && member.spec.strip_prefix("file:")
                                    == Some(source.location.as_str())
                        })
                });
        }
        if !crate::arborist::local::is_tarball(&edge.spec)
            && (edge.spec.starts_with("file:")
                || edge.spec.starts_with("./")
                || edge.spec.starts_with("../"))
        {
            return source.is_top()
                && crate::arborist::local::directory_request(&edge.from, &edge.spec)
                    .is_some_and(|requested| target.target.as_deref() == Some(&requested));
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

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

fn matches_fetch_path(url: &str, fetch: Option<&str>) -> bool {
    let (Some(path), Some(fetch)) = (url.strip_prefix("file:"), fetch) else {
        return false;
    };
    path == fetch || path.replace('\\', "/") == fetch.replace('\\', "/")
}

impl Edge {
    /// Arbitrary remote tarballs require an explicit project declaration;
    /// registry-generated tarball URLs are handled by the registry client.
    pub(crate) fn check_remote(&self, workspace: bool) -> Result<(), crate::Error> {
        if ((!workspace && !self.from.is_empty()) || self.spec != self.raw_spec)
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

// Older locks also contain git:// and hosted shorthand without a hash.
// Keep ordinary registry tarballs off the argument parser's hot path.
pub(crate) fn git_resolution(url: &str) -> bool {
    url.starts_with("git+")
        || (!url.ends_with(".tgz") || !url.contains("/-/") || url.contains('#')) && is_git(url)
}

pub(crate) fn locked_request<'a>(
    lock: &'a crate::Shrinkwrap,
    from: &str,
    name: &str,
) -> Option<&'a str> {
    let old = lock.packages.get(from)?;
    [
        "dependencies",
        "optionalDependencies",
        "devDependencies",
        "peerDependencies",
    ]
    .iter()
    .find_map(|section| {
        crate::node::dependency_metadata(&old[*section], name)?
            .as_str()
            .filter(|s| !s.is_empty())
    })
}

fn satisfies(version: &str, spec: &str) -> bool {
    let opts = Options {
        loose: true,
        ..Options::default()
    };
    let Ok(version) = SemVer::parse_with(version, opts) else {
        return false;
    };
    Range::parse_with(spec, opts).is_ok_and(|r| r.test(&version))
}

impl Node {
    /// Check an npm package argument, including the requested install name.
    pub fn satisfies(&self, request: &str) -> bool {
        modpkg_npm_package_arg::npa(request, Path::new(".")).is_ok_and(|p| self.satisfies_spec(&p))
    }

    /// Check a pre-parsed positional argument against this node.
    pub fn satisfies_spec(&self, spec: &PackageSpec) -> bool {
        if spec.name.as_deref().is_some_and(|name| name != self.name) {
            return false;
        }
        // Node.satisfies creates a synthetic requestor at the root.
        // Only positional queries have this base. Installed dependencies
        // use their own requestor and directory permissions separately.
        if spec.kind == Kind::Directory {
            let (Some(target), Some(fetch)) = (&self.target, &spec.fetch_spec) else {
                return false;
            };
            let base = spec.base.as_deref().unwrap_or_else(|| Path::new("."));
            return modpkg_npm_package_arg::node_relative(&base.join(target), Path::new(fetch))
                .is_ok_and(|path| path.as_os_str().is_empty());
        }
        self.valid_spec(spec)
    }

    pub fn dep_valid(&self, requested: &str) -> bool {
        self.check_dependency(Some(requested), None)
            .unwrap_or(false)
    }

    // Edge.satisfiedBy asks a boolean question. An invalid primary can
    // still have a matching alternate. Keep check_dependency fallible for
    // callers that need a diagnostic or are validating a fetch request.
    pub(crate) fn accepts_spec(&self, spec: &str, accept: Option<&str>) -> bool {
        self.dep_valid(spec) || accept.is_some_and(|other| self.dep_valid(other))
    }

    /// Distinguish malformed dependency requests from ordinary nonmatches.
    /// The caller can attach the returned diagnostic to the requesting node.
    pub fn check_dependency(
        &self,
        requested: Option<&str>,
        accept: Option<&str>,
    ) -> Result<bool, crate::Error> {
        let spec = requested.ok_or_else(|| {
            crate::Error::new(
                "EINVALIDSPEC",
                format!("Invalid dependency specifier for {}", self.name),
            )
        })?;
        let spec = if spec.is_empty() { "*" } else { spec };
        let parsed = resolve(Some(&self.name), spec, Path::new("."))
            .map_err(|error| crate::Error::new(error.code, error.message))?;
        Ok(self.valid_spec(&parsed) || accept.is_some_and(|s| self.dep_valid(s)))
    }

    /// Validate a string or a serialized npm-package-arg request. Reparse
    /// rawSpec so callers cannot override the inferred source with a forged
    /// type or fetchSpec. The requester owns the resulting diagnostics.
    pub fn dep_valid_request(
        &self,
        requested: &serde_json::Value,
        accept: Option<&str>,
        errors: &mut Vec<serde_json::Value>,
    ) -> bool {
        // lib/dep-valid.js validates the alternate request independently,
        // including its own diagnostics, only after the primary fails.
        let fallback = |errors: &mut Vec<serde_json::Value>| {
            accept.is_some_and(|raw| {
                self.dep_valid_request(&serde_json::Value::from(raw), None, errors)
            })
        };
        let invalid = |message: &str| {
            serde_json::json!({
                "message": message,
                "dependency": self.name,
                "requested": requested,
            })
        };
        let kind = requested.get("type").and_then(serde_json::Value::as_str);
        // dep-valid.js rejects falsy requests before the type switch.
        // A truthy non-string with no type falls through to its default.
        let supported = kind.is_some_and(|value| {
            matches!(
                value,
                "version" | "range" | "tag" | "alias" | "remote" | "directory" | "file" | "git"
            )
        });
        if !requested.is_string() && crate::node::truthy(requested) && !supported {
            errors.push(invalid("Unsupported dependency type"));
            return false;
        }
        let raw = requested
            .as_str()
            .or_else(|| kind.and_then(|_| requested["rawSpec"].as_str()));
        let Some(raw) = raw else {
            errors.push(invalid("Invalid dependency specifier"));
            // A missing primary still permits a separate string request.
            // Malformed serialized specs must continue to fail closed.
            return !crate::node::truthy(requested) && fallback(errors);
        };
        let spec = if raw.is_empty() { "*" } else { raw };
        let parsed = match resolve(Some(&self.name), spec, Path::new(".")) {
            Ok(spec) => spec,
            Err(error) => {
                errors.push(invalid(&error.message));
                return requested.is_string() && fallback(errors);
            }
        };
        if kind.is_some_and(|value| serde_json::json!(parsed.kind) != value) {
            errors.push(invalid("Inconsistent dependency type"));
            return false;
        }
        // This API has no installed requestor. Match linkValid using
        // the parsed request's lexical root, as for a positional selector.
        // Never trust a caller-supplied fetchSpec over the reparsed path.
        self.satisfies_spec(&parsed) || fallback(errors)
    }

    /// Directory dependencies under install-links must be copies. Workspace
    /// members remain links regardless of the project's install-links setting.
    pub fn directory_valid(&self, target: &str, install_links: bool, workspace: bool) -> bool {
        if install_links && !workspace {
            self.target.is_none()
        } else {
            self.target.as_deref() == Some(target)
        }
    }

    fn valid_spec(&self, spec: &PackageSpec) -> bool {
        // Use the same effective resolution as Node.matches. Resolve legacy
        // metadata lazily so ordinary semver checks need no URL parsing.
        // Link.resolved is always a relative file: URL, even when its
        // target carries a registry tarball or a git origin. Such URLs
        // cannot satisfy remote, tag or git requests through the link.
        let resolved = || match &self.target {
            Some(_) => None,
            None => self.identity_resolution(),
        };
        let fetch = spec.fetch_spec.as_deref();
        match spec.kind {
            Kind::Version | Kind::Range => {
                fetch.is_some_and(|s| s == "*" || satisfies(self.version(), s))
            }
            Kind::Remote => fetch.is_some() && resolved().as_deref() == fetch,
            // npm validates the classified resolution, since hosted git
            // repositories can use the same URL scheme as a tarball.
            Kind::Tag => resolved().as_deref().is_some_and(|url| {
                modpkg_npm_package_arg::npa(url, Path::new("."))
                    .is_ok_and(|request| request.kind == Kind::Remote)
            }),
            Kind::Alias => spec
                .sub_spec
                .as_deref()
                .is_some_and(|sub| self.valid_spec(sub)),
            Kind::Directory => spec
                .raw_spec
                .strip_prefix("file:")
                .is_some_and(|t| self.directory_valid(t, false, false)),
            Kind::File => {
                let resolved = resolved();
                self.target.is_none()
                    && spec
                        .save_spec
                        .as_deref()
                        .is_some_and(|expected| match resolved.as_deref() {
                            Some(url) => {
                                // Locks can retain a relative saveSpec, while
                                // installed nodes carry the absolute fetchSpec.
                                url == expected
                                    || url.contains('\\') && url.replace('\\', "/") == expected
                                    || matches_fetch_path(url, fetch)
                            }
                            None => {
                                self.package["_requested"]["saveSpec"].as_str() == Some(expected)
                            }
                        })
            }
            Kind::Git => {
                let Some(repo) = resolved()
                    .as_deref()
                    .and_then(|s| resolve(None, s, Path::new(".")).ok())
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
                    .is_none_or(|range| satisfies(self.version(), range))
            }
        }
    }
}
impl Tree {
    // A resolved SHA cannot tell us which branch or tag was originally
    // requested. Compare the requesting node's recorded git committish.
    pub(crate) fn changed_git_ref(&self, edge: &Edge, target: &Node) -> bool {
        self.changed_git_request(edge, target, &edge.spec)
            && !self
                .inventory
                .get(&edge.from)
                .and_then(|source| edge.accept(source))
                .is_some_and(|alt| self.locked_request_matches(edge, target, alt))
    }

    fn locked_request_matches(&self, edge: &Edge, target: &Node, spec: &str) -> bool {
        !self.changed_git_request(edge, target, spec) && target.dep_valid(spec)
    }

    fn changed_git_request(&self, edge: &Edge, target: &Node, spec: &str) -> bool {
        if !target.locked_git {
            return false;
        }
        let Some(previous) = self
            .original
            .as_ref()
            .and_then(|lock| locked_request(lock, &edge.from, &edge.name))
            .or_else(|| target.git_request(&edge.from))
        else {
            return false;
        };
        if previous == spec {
            return false;
        }
        let parse = |s: &str| {
            resolve(Some(&edge.name), s, Path::new("."))
                .ok()
                .filter(|v| v.kind == Kind::Git)
        };
        let (Some(before), Some(after)) = (parse(previous), parse(spec)) else {
            return false;
        };
        let requested = after.git_committish.as_deref().unwrap_or_default();
        after.git_range.is_none()
            && !((40..=64).contains(&requested.len())
                && requested.bytes().all(|c| c.is_ascii_hexdigit()))
            && before.git_committish.as_deref().unwrap_or_default() != requested
    }

    pub fn edge_valid(&self, edge: &Edge) -> bool {
        self.edge_valid_with_install_links(edge, false)
    }

    /// Validate an installed edge using npm's directory installation policy.
    pub fn edge_valid_with_install_links(&self, edge: &Edge, install_links: bool) -> bool {
        if !self.edge_satisfied(edge, install_links) {
            return false;
        }
        let Some(target) = edge.to.as_deref().and_then(|to| self.inventory.get(to)) else {
            return true;
        };
        if target.override_context.is_none() || target.edges_out.is_empty() {
            return true;
        }
        !target.override_conflict(
            self.inventory
                .get(&edge.from)
                .and_then(|n| n.override_context.as_ref())
                .map(|context| context.child(edge))
                .as_ref(),
        )
    }

    // CanPlaceDep can keep an already satisfying provider even when an
    // incoming override context conflicts with its other consumers. npm
    // reports INVALID for the edge while keeping the same locked version.
    pub(crate) fn edge_installable(&self, edge: &Edge) -> bool {
        if self.edge_valid(edge) {
            return true;
        }
        if edge.kind != crate::EdgeType::Prod
            || edge.from.is_empty()
            || edge.spec != edge.raw_spec
            || !self.edge_satisfied(edge, false)
        {
            return false;
        }
        let Some(target) = edge.to.as_deref().and_then(|to| self.inventory.get(to)) else {
            return false;
        };
        target.target.is_none()
            && target.package_name() == edge.name
            && modpkg_node_semver::satisfies(target.version(), &edge.spec)
            && target.edges_in.iter().any(|(from, name)| {
                let owner = &self.inventory.nodes[from];
                let other = &owner.edges_out[name];
                from != &edge.from
                    && !owner.is_top()
                    && other.kind == crate::EdgeType::Prod
                    && other.spec == edge.spec
                    && other.raw_spec == edge.raw_spec
                    && self.edge_valid(other)
            })
    }

    fn edge_satisfied(&self, edge: &Edge, install_links: bool) -> bool {
        let Some(source) = self.inventory.get(&edge.from) else {
            return false;
        };
        let Some(target) = edge.to.as_deref().and_then(|to| self.inventory.get(to)) else {
            return edge.optional();
        };
        if target.inert() {
            return edge.optional();
        }
        // Edge.satisfiedBy compares the exact install name before any
        // directory-specific check, even for a normalized child lookup.
        if target.name != edge.name {
            return false;
        }
        if edge.override_key.is_some() && self.changed_git_ref(edge, target) {
            return false;
        }
        if self.peer_local(edge, source, target) {
            return false;
        }
        if target.target.as_deref() == Some("") {
            if crate::arborist::local::explicit_self_link(source, edge) {
                return true;
            }
            // An explicit project self-link can also provide a compatible
            // release to another consumer. A lock entry alone must never
            // turn the project into a provider for an unrelated request.
            if !edge.from.is_empty()
                && edge.spec == edge.raw_spec
                && edge.override_key.is_none()
                && Range::parse(&edge.spec).is_ok()
                && self.root().is_some_and(|root| {
                    root.edges_out.get(&edge.name).is_some_and(|request| {
                        request.to == edge.to
                            && crate::arborist::local::explicit_self_link(root, request)
                    })
                })
            {
                return self.satisfied_by(edge, target);
            }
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
        if install_links && !edge.workspace() && !self.is_workspace(target) {
            return self.satisfied_by_mode(edge, target, true);
        }
        if !crate::arborist::local::is_tarball(&edge.spec)
            && (edge.spec.starts_with("file:")
                || edge.spec.starts_with("./")
                || edge.spec.starts_with("../"))
        {
            // Read-only inspection applies dep-valid.js to both requests.
            // A copied directory's resolved field alone does not make it
            // a link. Install-time directory grants are checked separately.
            if self.inventory.inspection_base.is_some() && !edge.workspace() {
                return self.satisfied_by(edge, target);
            }
            // loadActual synthesizes absolute file: edges for global links.
            // Compare the physical target without authorizing a new directory.
            if let (true, Some(base), Some(real), Some(spec)) = (
                edge.from.is_empty(),
                &self.inventory.global_root,
                &target.target,
                edge.spec.strip_prefix("file:"),
            ) {
                return target.location.strip_prefix("node_modules/") == Some(edge.name.as_str())
                    && base.join(real) == Path::new(spec);
            }
            if self.root().is_some_and(|root| {
                root.directories().is_some_and(|dirs| {
                    dirs.matches(edge, source, target)
                        || dirs.workspace_sibling(root, edge).is_some_and(|key| {
                            target.target.as_deref() == Some(key)
                                && target.location == format!("node_modules/{}", edge.name)
                                && target.package_name() == edge.name
                        })
                })
            }) {
                return true;
            }
            if !source.is_top() {
                return self.archive_edge_valid(edge, target);
            }
            return crate::arborist::local::edge_directory(edge).is_some_and(|requested| {
                target.target.as_deref() == Some(&requested)
                    || (edge.from.is_empty()
                        && !edge.workspace()
                        && target.target.is_none()
                        && target.package["resolved"]
                            .as_str()
                            .and_then(|s| s.strip_prefix("file:"))
                            == Some(requested.as_str()))
                    || self.shadowed_local(&requested, Some(edge))
            });
        }
        if edge.kind == crate::EdgeType::Workspace {
            // A version-qualified workspace override can have a registry
            // spec. Test both requests against the discovered link only.
            if edge.override_key.is_some() {
                return target.target.is_some()
                    && target.target.as_deref() == edge.raw_spec.strip_prefix("file:")
                    && self.satisfied_by(edge, target);
            }
            return target.target.as_deref() == edge.spec.strip_prefix("file:");
        }
        self.satisfied_by(edge, target)
    }

    /// Only dependency bundles are immutable archive payloads. A root's own
    /// bundle declaration must not suppress its project overrides.
    pub fn satisfied_by(&self, edge: &Edge, target: &Node) -> bool {
        self.satisfied_by_mode(edge, target, false)
    }

    fn satisfied_by_mode(&self, edge: &Edge, target: &Node, install_links: bool) -> bool {
        if target.name != edge.name {
            return false;
        }
        let Some(source) = self.inventory.get(&edge.from) else {
            return false;
        };
        let accept = edge.accept(source);
        // Link.version follows the live target even when the package
        // snapshot still describes a previous release. Preserve the link's
        // own name, directory identity and source checks for every spec.
        let refreshed = target.target.as_ref().and_then(|_| {
            let version = self.attached_version(target);
            (version != target.version()).then(|| {
                let mut link = Box::new(target.clone());
                link.version = Some(version.to_owned());
                link
            })
        });
        let satisfies = |spec: &str| {
            let target = refreshed.as_deref().unwrap_or(target);
            if install_links {
                use crate::arborist::local::inspected_directory;

                // linkValid checks each request separately. A directory
                // accepts only a physical copy, but the same link may still
                // satisfy a registry range supplied as an alternative.
                if target.target.is_some() {
                    let matches = |s: &str| !inspected_directory(s) && target.dep_valid(s);
                    return matches(spec) || accept.is_some_and(matches);
                }
                if inspected_directory(spec) || accept.is_some_and(inspected_directory) {
                    return true;
                }
            }
            // npm resolves directory requests from the requesting package.
            // The candidate can belong to a virtual placement group, so it
            // need not occupy the edge's currently installed location.
            let project = self.inventory.inspection_base.as_deref();
            if let (Some(project), Some(location)) = (project, &target.target) {
                let matches = |request: &str| {
                    use crate::arborist::local::{
                        inspected_directory, inspected_directory_matches as linked,
                    };

                    if inspected_directory(request) {
                        return linked(project, source, edge, request, location);
                    }
                    target.dep_valid(request)
                };
                return matches(spec) || accept.is_some_and(matches);
            }
            if let Some(project) = project {
                use crate::arborist::local::{inspected_tarball, inspected_tarball_matches};

                let resolution = target.package["resolved"].as_str();
                if let Some(url) = resolution.filter(|s| inspected_tarball(s)) {
                    let matches = |request: &str| {
                        inspected_tarball_matches(project, source, edge, request, url)
                            .unwrap_or_else(|| target.dep_valid(request))
                    };
                    return matches(spec) || accept.is_some_and(matches);
                }
            }
            if source.is_top() && target.target.is_some() {
                let base = if edge.override_key.is_some() && spec == edge.spec {
                    ""
                } else {
                    &source.location
                };
                // dep-valid.js resolves both the primary and the accepted
                // request with fromPath(requestor), including when the
                // primary is a registry range and the alternate is local.
                let matches = |request: &str| {
                    if let Some(dir) = crate::arborist::local::directory_request(base, request) {
                        return target.directory_valid(&dir, false, false);
                    }
                    target.dep_valid(request)
                };
                return matches(spec) || accept.is_some_and(matches);
            }
            // lib/dep-valid.js compares each named ref with the lock
            // independently, including an alternate after a failed range.
            if target.locked_git {
                return self.locked_request_matches(edge, target, spec)
                    || accept.is_some_and(|alt| self.locked_request_matches(edge, target, alt));
            }
            target.accepts_spec(spec, accept)
        };
        let Some(key) = edge.override_key.as_deref() else {
            return satisfies(&edge.spec);
        };
        if self.override_bundle_member(target) {
            return satisfies(&edge.raw_spec);
        }
        satisfies(&edge.spec) || (satisfies(&edge.raw_spec) && !satisfies(key))
    }

    // Edge.satisfiedBy and registry-package-name.js both use the live
    // inDepBundle getter. A lock hint cannot turn a project bundle into
    // a dependency bundle or restore a removed declaration. Detached
    // placement candidates have no graph here, only archive metadata.
    pub(crate) fn override_bundle_member(&self, node: &Node) -> bool {
        if !node.location.contains("/node_modules/") {
            return false;
        }
        if self
            .inventory
            .get(&node.location)
            .is_some_and(|entry| std::ptr::eq(entry, node))
        {
            self.in_dependency_bundle(node)
        } else {
            self.is_archive_member(node)
        }
    }
}

// npm/cli 7acc3775 lib/edge.js satisfiedBy, lib/dep-valid.js range and
// alias branches, and lib/link.js get version.
#[cfg(test)]
#[test]
fn attached_link_requests_follow_the_target_but_not_a_candidate_in_the_same_slot() {
    use crate::{Arborist, Shrinkwrap};
    use serde_json::json;

    for (spec, alternate) in [("2", false), ("npm:pkg@2", false), ("3", true)] {
        let mut root = json!({"name":"root","dependencies":{"dep":spec}});
        if alternate {
            root["acceptDependencies"] = json!({"dep":"2"});
        }
        let slot = "node_modules/dep";
        let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":{
            "":root,
            "lib":{"name":"pkg","version":"1.0.0"},
            (slot):{"link":true,"resolved":"lib"}
        }}))
        .unwrap();
        let mut tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
        let candidate = tree.inventory.get(slot).unwrap().clone();
        for (version, valid) in [("1.0.0", false), ("2.0.0", true), ("4.0.0", false)] {
            tree.inventory.nodes["lib"].package["version"] = json!(version);
            let edge = &tree.root().unwrap().edges_out["dep"];
            assert_eq!(tree.edge_valid(edge), valid, "{spec} {version}");
            assert!(!tree.satisfied_by(edge, &candidate));
        }
    }
}

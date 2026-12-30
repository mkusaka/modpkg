//! Supplemental metadata for pre-v2 locks. Port of build-ideal-tree.js
//! #inflateAncientLockfile, retaining the existing dependency graph and pins.
use crate::{Edge, Error, Node, Tree};
use serde_json::Value;

#[derive(Clone, Copy, Debug)]
pub(super) struct Warnings {
    destination: Option<u64>,
    sink: Sink,
}

#[derive(Clone, Copy, Debug)]
enum Sink {
    Basic(fn(&str, &str, Option<&str>)),
    Detailed(fn(&str, &str, Option<&str>, Option<&str>)),
}

impl Warnings {
    fn report(&self, heading: &str, message: &str, code: Option<&str>, method: Option<&str>) {
        match self.sink {
            Sink::Basic(warn) => warn(heading, message, code),
            Sink::Detailed(warn) => warn(heading, message, code, method),
        }
    }
}

impl crate::Arborist {
    /// Report old lockfile migration and failed supplemental requests.
    /// The callback receives the heading, message and optional error code.
    pub fn with_legacy_warnings(
        mut self,
        destination: Option<u64>,
        warn: fn(&str, &str, Option<&str>),
    ) -> Self {
        self.legacy_warnings = Some(Warnings {
            destination,
            sink: Sink::Basic(warn),
        });
        self
    }

    /// Include the HTTP method for recognized registry metadata failures.
    /// No URL, response body or transport error text is forwarded.
    pub fn with_legacy_diagnostics(
        mut self,
        destination: Option<u64>,
        warn: fn(&str, &str, Option<&str>, Option<&str>),
    ) -> Self {
        self.legacy_warnings = Some(Warnings {
            destination,
            sink: Sink::Detailed(warn),
        });
        self
    }
}

impl Tree {
    pub(super) fn legacy_request(&self, node: &Node, bundled: bool) -> Option<Edge> {
        if node.is_top() || node.target.is_some() || !bundled && node.package["inBundle"] == true {
            return None;
        }
        let mut request = node.edges_in.iter().find_map(|(from, name)| {
            let edge = self.inventory.get(from)?.edges_out.get(name)?;
            self.edge_valid(edge).then(|| edge.clone())
        })?;
        if node.package["resolved"]
            .as_str()
            .is_some_and(super::local::is_tarball)
        {
            // Loading a local manifest reads a file. Only the project's own
            // declaration, already validated by load_local_nodes, permits it.
            return (request.from.is_empty()
                && request.raw_spec == request.spec
                && super::local::is_tarball(&request.spec))
            .then_some(request);
        }
        let version = node.version.as_deref()?;
        modpkg_node_semver::SemVer::parse(version).ok()?;
        let names = self.registry_package_names(node);
        if names.len() != 1 || names[0] != node.package_name() {
            return None;
        }
        request.spec = if node.name == names[0] {
            version.to_owned()
        } else {
            format!("npm:{}@{version}", names[0])
        };
        request.raw_spec.clone_from(&request.spec);
        Some(request)
    }

    // An ancient lock has packages and pins, but no "requires" maps.
    // Follow only registry ranges that resolve to already locked providers.
    // Embedded packages contribute declarations, never new script or bin data.
    fn restore_ancient_requests(&mut self, location: &str, manifest: &Value) -> bool {
        let owner = &self.inventory.nodes[location];
        if !owner.edges_out.is_empty() || owner.target.is_some() {
            return false;
        }
        let mut pkg = owner.package.clone();
        for field in [
            "dependencies",
            "optionalDependencies",
            "peerDependencies",
            "peerDependenciesMeta",
        ] {
            if manifest[field].is_object() {
                pkg[field] = manifest[field].clone();
            }
        }
        let Ok(roots) = super::bundles::names(manifest) else {
            return false;
        };
        if !roots.is_empty() {
            for name in &roots {
                let path = format!("{location}/node_modules/{name}");
                if !self
                    .inventory
                    .get(&path)
                    .is_some_and(|node| node.package["inBundle"] == true)
                {
                    return false;
                }
            }
            pkg["bundleDependencies"] = roots.into();
        }
        let Ok(candidate) = Node::for_install(location, pkg, self.legacy_peer_deps) else {
            return false;
        };
        if candidate.edges_out.is_empty() {
            return false;
        }
        for edge in candidate.edges_out.values() {
            let Some(to) = self.resolve(location, &edge.name) else {
                if edge.optional() {
                    continue;
                }
                return false;
            };
            let child = &self.inventory.nodes[&to];
            if child.target.is_some()
                || modpkg_node_semver::Range::parse(&edge.spec).is_err()
                || !child.dep_valid(&edge.spec)
            {
                return false;
            }
        }
        let node = &mut self.inventory.nodes[location];
        node.package = candidate.package;
        node.edges_out = candidate.edges_out;
        true
    }

    pub(super) fn inflate_legacy(
        &mut self,
        updates: &[String],
        fetch: &mut impl FnMut(&Edge) -> Result<Value, Error>,
        warnings: Option<Warnings>,
    ) {
        let Some(original) = self.original.as_ref().filter(|sw| sw.version == 1) else {
            return;
        };
        let heading = if original.ancient {
            "ancient lockfile"
        } else {
            "old lockfile"
        };
        if let Some(report) =
            warnings.filter(|w| original.ancient || w.destination.is_none_or(|v| v >= 3))
        {
            let message = concat!(
                "\nThe package-lock.json file was created with an old version of npm,\n",
                "so supplemental metadata must be fetched from the registry.\n\n",
                "This is a one-time fix-up, please be patient...\n",
            );
            report.report(heading, message, None, None);
        }
        let ancient = original.ancient;
        let mut seen = std::collections::HashSet::new();
        loop {
            let mut supplemental = Vec::new();
            for (loc, node) in self.inventory.iter() {
                if updates.contains(&node.name) || ancient && seen.contains(loc) {
                    continue;
                }
                let bundled = ancient && self.is_archive_member(node);
                let Some(request) = self.legacy_request(node, bundled) else {
                    continue;
                };
                if ancient {
                    seen.insert(loc.to_owned());
                }
                // npm preserves usable locked packages if supplemental metadata
                // is unavailable, e.g. an offline cache containing only tarballs.
                let pkg = match fetch(&request) {
                    Ok(pkg) => pkg,
                    Err(err) => {
                        // Do not log URLs, local paths or transport error text.
                        if let Some(report) = warnings {
                            let name = node.package_name();
                            let version = node.version.as_deref().unwrap_or_default();
                            let valid = modpkg_validate_npm_package_name::validate(name);
                            if !valid.valid_for_old_packages
                                || modpkg_node_semver::SemVer::parse(version).is_err()
                            {
                                continue;
                            }
                            let detail = format!("Could not fetch metadata for {name}@{version}");
                            // Registry manifests use GET. The CLI wraps the
                            // transport's sanitized status in EFETCH. Never infer
                            // a method from a tarball or arbitrary error text.
                            let missing = matches!(report.sink, Sink::Detailed(_))
                                && err.code == "EFETCH"
                                && err.message == "E404: registry request failed"
                                && !super::local::is_tarball(&request.spec);
                            if missing {
                                report.report(heading, &detail, Some("E404"), Some("GET"));
                            } else {
                                report.report(heading, &detail, Some(err.code), None);
                            }
                        }
                        continue;
                    }
                };
                if pkg["name"] != node.package_name()
                    || pkg["version"] != node.package["version"]
                    || !bundled && !crate::diff::same_source(&pkg, &node.package)
                {
                    continue;
                }
                supplemental.push((loc.to_owned(), pkg, bundled));
            }
            if supplemental.is_empty() {
                break;
            }
            let mut changed = false;
            for (loc, pkg, bundled) in supplemental {
                if ancient {
                    changed |= self.restore_ancient_requests(&loc, &pkg);
                } else {
                    self.restore_legacy_bundle(&loc, &pkg);
                }
                if bundled {
                    continue;
                }
                let locked = &mut self.inventory.nodes[&loc].package;
                // Never replace dependency requests, origin or integrity using
                // a supplemental manifest. Script policy still runs at reify.
                for field in [
                    "license",
                    "deprecated",
                    "engines",
                    "funding",
                    "os",
                    "cpu",
                    "libc",
                    "hasInstallScript",
                ] {
                    if !pkg[field].is_null() {
                        locked[field] = pkg[field].clone();
                    }
                }
                if !pkg["bin"].is_null() {
                    let bins = modpkg_bin_links::bins(&pkg);
                    if !bins.is_empty() {
                        locked["bin"] = Value::Object(
                            bins.into_iter()
                                .map(|(k, v)| (k, v.to_string_lossy().replace('\\', "/").into()))
                                .collect(),
                        );
                    }
                }
                if ["preinstall", "install", "postinstall"]
                    .iter()
                    .any(|event| pkg["scripts"][event].is_string())
                {
                    locked["hasInstallScript"] = true.into();
                }
            }
            if !changed {
                break;
            }
            self.resolve_edges();
        }
        // Inventory indexes include license and funding.
        for (_, node) in std::mem::take(&mut self.inventory).nodes {
            self.inventory.add(node);
        }
    }
}

// npm/cli 7acc3775 #inflateAncientLockfile assigns node.package, which
// reloads dependencies using the existing node's legacyPeerDeps mode.
#[cfg(test)]
#[test]
fn ancient_supplement_restores_prod_requests_despite_ignored_bad_peers() {
    use crate::{Arborist, Shrinkwrap};
    use serde_json::json;

    let owner = "node_modules/owner";
    for legacy in [false, true] {
        let lock = Shrinkwrap::from_json(json!({
            "lockfileVersion":3,
            "packages":{
                "":{"dependencies":{"owner":"1"}},
                (owner):{"version":"1.0.0"},
                "node_modules/leaf":{"version":"1.0.0"}
            }
        }))
        .unwrap();
        let mut tree = Arborist::new(".")
            .with_legacy_peer_deps(legacy)
            .read_virtual(lock, None)
            .unwrap();
        let manifest = json!({"dependencies":{"leaf":"1"},"peerDependencies":{"bad":31}});
        assert_eq!(tree.restore_ancient_requests(owner, &manifest), legacy);
        tree.resolve_edges();
        let node = tree.inventory.get(owner).unwrap();
        assert!(!node.edges_out.contains_key("bad"));
        if legacy {
            assert_eq!(node.package["peerDependencies"]["bad"], 31);
            assert!(tree.edge_valid(&node.edges_out["leaf"]));
        } else {
            assert!(node.edges_out.is_empty());
        }
    }
}

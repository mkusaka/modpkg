//! Supplemental metadata for pre-v2 locks. Port of build-ideal-tree.js
//! #inflateAncientLockfile, retaining the existing dependency graph and pins.
use crate::{Edge, Error, Node, Tree};
use serde_json::Value;

impl Tree {
    fn legacy_request(&self, node: &Node) -> Option<Edge> {
        if node.is_top() || node.target.is_some() || node.package["inBundle"] == true {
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

    pub(super) fn inflate_legacy(
        &mut self,
        updates: &[String],
        fetch: &mut impl FnMut(&Edge) -> Result<Value, Error>,
    ) {
        if !self.original.as_ref().is_some_and(|sw| sw.version == 1) {
            return;
        }
        let mut supplemental = Vec::new();
        for (loc, node) in self.inventory.iter() {
            if updates.contains(&node.name) {
                continue;
            }
            let Some(request) = self.legacy_request(node) else {
                continue;
            };
            // npm preserves usable locked packages if supplemental metadata
            // is unavailable, e.g. an offline cache containing only tarballs.
            let Ok(pkg) = fetch(&request) else { continue };
            if pkg["name"] != node.package_name()
                || pkg["version"] != node.package["version"]
                || !crate::diff::same_source(&pkg, &node.package)
            {
                continue;
            }
            supplemental.push((loc.to_owned(), pkg));
        }
        if supplemental.is_empty() {
            return;
        }
        for (loc, pkg) in supplemental {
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
        // Inventory indexes include license and funding.
        for (_, node) in std::mem::take(&mut self.inventory).nodes {
            self.inventory.add(node);
        }
    }
}

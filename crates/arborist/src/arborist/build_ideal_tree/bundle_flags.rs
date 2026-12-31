//! Flag contributions from before loading bundled children.
use crate::Tree;

impl Tree {
    // npm calculates flags before transplanted archive children shadow their
    // original hoisted providers. Keep that contribution for this plan only.
    // Actual dependency edges must continue to resolve to the archive.
    pub(in crate::arborist) fn remember_required_bundle_providers(&mut self) {
        let root = &self.inventory.nodes[""];
        for direct in root.edges_out.values() {
            let Some(owner) = direct.to.as_deref().and_then(|loc| self.inventory.get(loc)) else {
                continue;
            };
            if owner.target.is_some()
                || owner.in_node_modules() != Some("")
                || owner
                    .package
                    .get("bundleDependencies")
                    .or_else(|| owner.package.get("bundledDependencies"))
                    .is_none()
            {
                continue;
            }
            for edge in owner.edges_out.values() {
                if edge.kind != crate::EdgeType::Prod || !owner.bundles(&edge.name) {
                    continue;
                }
                let Some(archived) = edge.to.as_deref().and_then(|loc| self.inventory.get(loc))
                else {
                    continue;
                };
                if archived.in_node_modules() != Some(owner.location.as_str())
                    || !self.is_archive_member(archived)
                    || archived.package_name() != edge.name
                    || modpkg_node_semver::Range::parse(&edge.spec).is_err()
                {
                    continue;
                }
                let loc = crate::can_place_dep::child_location("", &edge.name);
                let Some(provider) = self.inventory.get(&loc) else {
                    continue;
                };
                if provider.target.is_none()
                    && provider.package_name() == edge.name
                    && provider.package["inBundle"] != true
                    && self.satisfied_by(edge, archived)
                    && provider.edges_in.iter().any(|(from, name)| {
                        let consumer = &self.inventory.nodes[from];
                        let request = &consumer.edges_out[name];
                        // The pre-transplant edge could be INVALID (e.g.
                        // owner wants b@1; this consumer placed b@2).
                        // calcDepFlags follows edge.to, not edge.valid.
                        // Both real, post-transplant edges must be valid.
                        request.kind == crate::EdgeType::Optional
                            && modpkg_node_semver::Range::parse(&request.spec).is_ok()
                            && self.satisfied_by(request, provider)
                            && consumer.in_node_modules() == Some("")
                            && owner.edges_out.get(&consumer.name).is_some_and(|request| {
                                request.kind == crate::EdgeType::Prod
                                    && request.to.as_deref() == Some(from)
                            })
                    })
                {
                    self.pre_bundle_providers
                        .entry(owner.location.clone())
                        .or_default()
                        .push(loc);
                }
            }
        }
    }
}

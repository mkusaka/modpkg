//! Frozen metadata for an archive npm never downloaded because the whole project was omitted.
use crate::{Arborist, EdgeType, Error, Flags, InstallStrategy, ReifyOptions, Tree};

impl Arborist {
    /// Recognize a direct registry archive in an omitted-project lock. This
    /// does not select a transport or waive source or content verification.
    pub fn with_frozen_omission_registry(mut self, registry: &str) -> Self {
        self.frozen_omission_registry = (registry != self.registry()).then(|| registry.to_owned());
        self
    }

    pub(super) fn unmaterialized_frozen_bundle(
        &self,
        tree: &Tree,
        options: ReifyOptions,
    ) -> Result<Option<String>, Error> {
        if !(options.omit.dev || options.omit.optional) {
            return Ok(None);
        }
        let Some(loc) = self.direct_frozen_bundle_pin(tree)? else {
            return Ok(None);
        };
        let flags = tree.calc_dep_flags(Flags::default());
        if tree
            .inventory
            .iter()
            .any(|(key, _)| !key.is_empty() && !tree.should_omit_at(key, flags[key], options.omit))
        {
            return Ok(None);
        }
        Ok(Some(loc))
    }

    // Only an all-optional closure reached through the single already validated
    // root declaration may disappear. A missing archive is not a source of
    // metadata; no child, replacement source or partially populated tree survives.
    pub(super) fn omit_unavailable_frozen_bundle(&self, tree: &mut Tree, location: &str) -> bool {
        let optional_root = tree.root().is_some_and(|root| {
            root.edges_out.len() == 1
                && root.edges_out.values().any(|edge| {
                    edge.kind == EdgeType::Optional && edge.to.as_deref() == Some(location)
                })
        });
        if !optional_root {
            return false;
        }
        let Some(nodes) = tree.optional_set(location, &Default::default()) else {
            return false;
        };
        let flags = tree.calc_dep_flags(Flags::default());
        if nodes.len() + 1 != tree.inventory.iter().len()
            || nodes
                .iter()
                .any(|n| n.is_empty() || !flags[n.as_str()].optional)
        {
            return false;
        }
        for node in nodes {
            tree.inventory.delete(&node);
        }
        tree.resolve_edges();
        true
    }

    // The private materializing path may use this identity only with the
    // ordinary verified archive extractor, followed by complete graph checks.
    pub(super) fn direct_frozen_bundle_pin(&self, tree: &Tree) -> Result<Option<String>, Error> {
        if self.linked
            || self.global_install
            || !self.overlays.is_empty()
            || self.install_strategy != InstallStrategy::Hoisted
        {
            return Ok(None);
        }
        let Some(root) = tree.root() else {
            return Ok(None);
        };
        if root.edges_out.len() != 1 || root.package.get("workspaces").is_some() {
            return Ok(None);
        }
        let edge = root.edges_out.values().next().unwrap();
        if !matches!(edge.kind, EdgeType::Dev | EdgeType::Optional)
            || edge.name.contains('/')
            || edge.spec != edge.raw_spec
            || modpkg_node_semver::Range::parse(&edge.raw_spec).is_err()
        {
            return Ok(None);
        }
        let Some(owner) = edge.to.as_deref().and_then(|to| tree.inventory.get(to)) else {
            return Ok(None);
        };
        if owner.in_node_modules() != Some("")
            || owner.target.is_some()
            || owner.package_name() != edge.name
            || !tree.satisfied_by(edge, owner)
            || !owner.package["integrity"]
                .as_str()
                .is_some_and(|s| modpkg_ssri::Integrity::parse(s).is_ok())
            || !tree.implicit_bundle(owner)?
        {
            return Ok(None);
        }
        // No local files, Git, redirects, query strings, arbitrary origins
        // or unverified lock-only identities qualify. The predicate does no I/O.
        let base = self
            .frozen_omission_registry
            .as_deref()
            .unwrap_or_else(|| self.registry());
        let Some(base) = url::Url::parse(base).ok().filter(|u| {
            matches!(u.scheme(), "https" | "http")
                && u.username().is_empty()
                && u.password().is_none()
                && u.query().is_none()
                && u.fragment().is_none()
                && u.path().ends_with('/')
        }) else {
            return Ok(None);
        };
        let Some(version) = owner
            .version
            .as_deref()
            .filter(|v| modpkg_node_semver::valid(v).is_some())
        else {
            return Ok(None);
        };
        let name = &edge.name;
        let Ok(expected) = base.join(&format!("{name}/-/{name}-{version}.tgz")) else {
            return Ok(None);
        };
        if Some(expected.as_str()) != owner.package["resolved"].as_str() {
            return Ok(None);
        }
        let nested = format!("{}/node_modules/", owner.location);
        if tree
            .inventory
            .iter()
            .any(|(loc, node)| node.target.is_some() || loc.starts_with(&nested))
        {
            return Ok(None);
        }
        Ok(Some(owner.location.clone()))
    }
}

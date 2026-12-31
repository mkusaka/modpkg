//! Frozen metadata for an archive npm never downloaded because the whole project was omitted.
use crate::{Arborist, EdgeType, Error, Flags, InstallStrategy, ReifyOptions, Tree};

impl Arborist {
    /// The configured registry is used only to recognize a pinned, wholly
    /// omitted archive. This setting does not grant permission to download it.
    pub fn with_frozen_omission_registry(mut self, registry: &str) -> Self {
        self.frozen_omission_registry = (registry != self.registry()).then(|| registry.to_owned());
        self
    }

    pub(super) fn unmaterialized_frozen_bundle(
        &self,
        tree: &Tree,
        options: ReifyOptions,
    ) -> Result<Option<String>, Error> {
        if !(options.omit.dev || options.omit.optional)
            || self.linked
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
        if !(edge.kind == EdgeType::Dev && options.omit.dev
            || edge.kind == EdgeType::Optional && options.omit.optional)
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
        // or unverified lock-only identities qualify. No fetch occurs here.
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
        let flags = tree.calc_dep_flags(Flags::default());
        if tree.inventory.iter().any(|(loc, node)| {
            !loc.is_empty()
                && (node.target.is_some()
                    || loc.starts_with(&nested)
                    || !tree.should_omit_at(loc, flags[loc], options.omit))
        }) {
            return Ok(None);
        }
        Ok(Some(owner.location.clone()))
    }
}

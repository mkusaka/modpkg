//! Save decisions from lib/arborist/reify.js. The caller stages both project
//! files so that a failed reification never commits just the manifest.
use crate::Arborist;
use modpkg_npm_package_arg::{Kind, PackageSpec};
use serde_json::Value;

impl Arborist {
    /// Local installs reach this step after global and dry-run handling.
    /// Update still writes the lock when it does not save manifest edits.
    pub fn should_save_ideal_tree(save: bool, update: bool) -> bool {
        save || update
    }

    /// Format a resolved add without replacing its source pin. A missing
    /// prefix requests an exact version. A workspace without a version
    /// keeps a wildcard rather than a path into the current checkout.
    pub fn saved_spec(
        name: &str,
        request: &PackageSpec,
        manifest: &Value,
        prefix: Option<&str>,
    ) -> String {
        if request.registry == Some(true) {
            let req = request.sub_spec.as_deref().unwrap_or(request);
            let version = manifest["version"].as_str().filter(|v| !v.is_empty());
            let mut range = match version {
                Some(v) => format!("{}{v}", prefix.unwrap_or_default()),
                None => "*".to_owned(),
            };
            if req.kind == Kind::Range
                && !matches!(req.raw_spec.as_str(), "*" | "")
                && prefix.is_some()
                && !modpkg_node_semver::subset_with(
                    &range,
                    &req.raw_spec,
                    modpkg_node_semver::Options {
                        loose: true,
                        include_prerelease: false,
                    },
                )
                .unwrap_or(false)
            {
                range.clone_from(&req.raw_spec);
            }
            if let Some(real) = manifest["name"].as_str().filter(|real| *real != name) {
                return format!("npm:{real}@{range}");
            }
            return range;
        }
        if request.hosted.is_some() {
            if let Some(host) = modpkg_hosted_git_info::from_url(&request.raw_spec) {
                let style = if host.auth.is_some() || host.representation == "https" {
                    "https"
                } else {
                    "shortcut"
                };
                return host.render(style, false, false);
            }
        }
        request
            .save_spec
            .as_ref()
            .unwrap_or(&request.raw_spec)
            .clone()
    }
}

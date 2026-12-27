//! npm/cli lib/arborist/reify.js #extractOrLink: an integrity digest
//! without a version or source cannot identify a package for extraction.
use crate::{shrinkwrap::InstallReference, Arborist, Shrinkwrap, Tree};
use serde_json::Value;
use std::{fs, io, path::Path};

fn absent(project: &Path, location: &str) -> bool {
    let mut path = project.to_owned();
    for part in location.split('/') {
        if matches!(part, "" | "." | "..") || part.contains(['\\', ':', '\0']) {
            return false;
        }
        path.push(part);
        match fs::symlink_metadata(&path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return true,
            Ok(meta) if meta.is_dir() => {}
            _ => return false,
        }
    }
    false
}

impl Arborist {
    pub const DAMAGED_LOCK_WARNING: &'static str = "invalid or damaged lockfile detected\n\
        please re-try this operation once it completes\n\
        so that the damage can be corrected, or perform\n\
        a fresh install with no lockfile if the problem persists.";

    /// Only ordinary, saved installs may defer unidentifiable leaves until
    /// the next pass. Do not guess a version from a digest or drop a legacy
    /// record that still has a usable source. Frozen loads remain strict.
    pub fn recover_install_snapshot<'a>(
        &self,
        bytes: &'a [u8],
        manifest: &Value,
    ) -> Option<(Tree, InstallReference<'a>, Vec<String>)> {
        let (mut lock, fields) = Shrinkwrap::parse_at(&self.path, bytes).ok()?;
        if lock.version != 2
            || self.linked
            || [
                "workspaces",
                "overrides",
                "bundleDependencies",
                "bundledDependencies",
                "patchedDependencies",
                "packageExtensions",
            ]
            .iter()
            .any(|key| manifest.get(*key).is_some())
        {
            return None;
        }
        let root = lock.packages.get("")?;
        let mut deferred = Vec::new();
        for (name, spec) in manifest["dependencies"].as_object()? {
            if !matches!(spec.as_str(), Some("" | "*"))
                || root["dependencies"][name] != *spec
                || !modpkg_validate_npm_package_name::validate(name).valid_for_new_packages
            {
                continue;
            }
            let location = format!("node_modules/{name}");
            let Some(meta) = lock.packages.get(&location) else {
                continue;
            };
            if meta.as_object()?.len() != 1
                || !meta["integrity"]
                    .as_str()
                    .is_some_and(|raw| modpkg_ssri::Integrity::parse(raw).is_ok())
                || fields["dependencies"][name] != *meta
                || !absent(&self.path, &location)
            {
                continue;
            }
            let prefix = format!("{location}/");
            let referenced = |pkg: &Value| {
                [
                    "devDependencies",
                    "optionalDependencies",
                    "peerDependencies",
                ]
                .iter()
                .any(|key| pkg[*key].get(name).is_some())
            };
            if referenced(manifest)
                || lock.packages.iter().any(|(key, pkg)| {
                    key.starts_with(&prefix)
                        || referenced(pkg)
                        || !key.is_empty() && pkg["dependencies"].get(name).is_some()
                        || pkg["resolved"] == location
                })
            {
                continue;
            }
            deferred.push(name.clone());
        }
        if deferred.is_empty() {
            return None;
        }
        for name in &deferred {
            lock.packages.shift_remove(&format!("node_modules/{name}"));
        }
        // Any other damage aborts the entire repair before staging files.
        lock.validate_install_format().ok()?;
        let tree = self.read_virtual(lock, Some(manifest.clone())).ok()?;
        let reference = InstallReference {
            bytes,
            fields,
            original: tree.original.clone()?,
        };
        Some((tree, reference, deferred))
    }
}

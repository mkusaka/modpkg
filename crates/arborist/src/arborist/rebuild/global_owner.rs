//! Strict allowScriptsOwnerPaths for linked global projects. A caller must
//! supply canonical sibling paths. No script or bin work crosses the prefix.
use super::super::reify::read_manifest;
use crate::{Arborist, Error, Tree};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

fn invalid(path: &Path) -> Error {
    Error::new("EINVALIDLOCATION", path.display().to_string())
}

fn review(arb: &Arborist, owner: &Path) -> Result<(), Error> {
    let tree = Arborist::new(owner).load_actual_force()?;
    let mut pending = Vec::new();
    for (location, node) in tree.inventory.iter() {
        if let Some(error) = node.errors.first() {
            return Err(error.clone());
        }
        if node.target.is_some() || !node.package["bin"].is_null() {
            return Err(invalid(owner));
        }
        if location.is_empty() {
            continue;
        }
        let path = owner.join(location);
        if path.canonicalize().ok().as_ref() != Some(&path) {
            return Err(invalid(&path));
        }
        // Do not let the external project's own policy, lock or declared
        // source attest to a dependency's execution permission.
        let task = super::Task {
            location: location.into(),
            path,
            manifest: node.package.clone(),
            metadata: serde_json::Value::Null,
            flags: Default::default(),
            link: false,
        };
        let policy = arb
            .strict_review_policy
            .as_ref()
            .or(arb.script_policy.as_ref());
        let denied = policy.is_some_and(|policy| {
            crate::install_scripts::omitted_decision(policy, &node.name) == Some(false)
        });
        if denied {
            continue;
        }
        let events = ["preinstall", "install", "postinstall"]
            .into_iter()
            .filter(|event| task.has_script(event))
            .collect::<Vec<_>>();
        if !events.is_empty() {
            pending.push(format!("  {location} ({})", events.join("; ")));
        }
    }
    if !pending.is_empty() {
        return Err(super::strict_error(arb, &pending, &[]));
    }
    Ok(())
}

pub(super) fn scan(
    arb: &Arborist,
    root: &Path,
    owners: &[PathBuf],
) -> Result<(Tree, HashMap<String, PathBuf>), Error> {
    let modules = root.join("node_modules");
    if !modules.symlink_metadata().is_ok_and(|m| m.is_dir()) {
        return Err(invalid(&modules));
    }
    let mut links = HashMap::new();
    for owner in owners {
        let manifest = owner.join("package.json");
        if owner == root
            || owner.parent() != root.parent()
            || owner.canonicalize().ok().as_ref() != Some(owner)
            || !manifest.symlink_metadata().is_ok_and(|m| m.is_file())
        {
            return Err(invalid(owner));
        }
        let pkg = read_manifest(owner)?;
        let name = pkg["name"].as_str().ok_or_else(|| invalid(owner))?;
        let valid = modpkg_validate_npm_package_name::validate(name);
        if name.contains('/') || !valid.valid_for_new_packages {
            return Err(invalid(owner));
        }
        let link = modules.join(name);
        if !link.is_symlink() || link.canonicalize().ok().as_ref() != Some(owner) {
            return Err(invalid(&link));
        }
        review(arb, owner)?;
        links.insert(format!("node_modules/{name}"), owner.clone());
    }
    let tree = arb.load_for_pack(&links)?;
    Ok((tree, links))
}

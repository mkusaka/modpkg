//! Selector precedence from lib/patched-dependencies.js.
use modpkg_node_semver::{compare, satisfies, subset, valid};

pub fn parse_selector(key: &str) -> (&str, Option<&str>) {
    if let Some((n, _)) = key.match_indices('@').find(|(n, _)| *n != 0) {
        (&key[..n], Some(&key[n + 1..]))
    } else {
        (key, None)
    }
}

pub fn match_selector<'a>(
    keys: impl Iterator<Item = &'a str>,
    name: &str,
    version: &str,
) -> Result<Option<&'a str>, Vec<&'a str>> {
    let mut fallback = None;
    let mut ranges = vec![];
    for key in keys {
        let (target, spec) = parse_selector(key);
        if target != name {
            continue;
        }
        match spec {
            None => fallback = Some(key),
            Some(s) if valid(s).is_some() => {
                if compare(s, version).is_ok_and(|c| c.is_eq()) {
                    return Ok(Some(key));
                }
            }
            Some(s) if satisfies(version, s) => ranges.push((key, s)),
            _ => {}
        }
    }
    let Some(mut best) = ranges.first().copied() else {
        return Ok(fallback);
    };
    for &(key, spec) in &ranges[1..] {
        if subset(spec, best.1) == Ok(true) {
            best = (key, spec);
        } else if subset(best.1, spec) != Ok(true) {
            return Err(ranges.iter().map(|x| x.0).collect());
        }
    }
    Ok(Some(best.0))
}
#[test]
fn exact_then_subset_then_name() {
    let keys = ["@scope/x", "@scope/x@^1", "@scope/x@~1.2", "@scope/x@1.2.3"];
    for (i, v) in ["2.0.0", "1.1.1", "1.2.4", "1.2.3"].iter().enumerate() {
        assert_eq!(
            match_selector(keys.into_iter(), "@scope/x", v),
            Ok(Some(keys[i]))
        );
    }
    assert!(match_selector(["x@>=1", "x@<3"].into_iter(), "x", "2.1.0").is_err());
}

use crate::{patch, Arborist, Error, Node, Tree};
use modpkg_npm_package_arg::{resolve, Kind};
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
    path::Path,
};

impl Arborist {
    /// npm uninstall allows dropping an explicitly removed package's orphaned selectors.
    pub fn with_allow_unused_patches(mut self, enabled: bool) -> Self {
        self.allow_unused_patches = enabled;
        self
    }

    pub fn with_removal(mut self, name: &str) -> Self {
        self.removals.insert(name.to_owned());
        self
    }

    /// Resolve only the project root's selectors. Never use a dependency's
    /// package.json as instructions to read or apply a patch.
    fn patches(
        &self,
        tree: &Tree,
        dropped: &mut Vec<String>,
    ) -> Result<HashMap<String, Value>, Error> {
        let root = tree
            .root()
            .ok_or_else(|| Error::new("EINVALIDLOCK", "Missing project root"))?;
        let mut result = HashMap::new();
        let mut used = HashSet::new();
        // Share reads only within this resolution. Reification must recheck the file.
        let mut integrities = HashMap::new();
        let settings = &root.package["patchedDependencies"];
        let map =
            if settings.is_null() {
                None
            } else {
                Some(settings.as_object().ok_or_else(|| {
                    Error::new("EPATCHFAILED", "Expected patchedDependencies object")
                })?)
            };
        for (loc, node) in tree.inventory.iter() {
            if loc.is_empty() {
                continue;
            }
            if (node.target.is_some() || node.is_top())
                && !node.package["patchedDependencies"].is_null()
            {
                return Err(Error::new("EPATCHWORKSPACE", loc));
            }
            let Some(map) = map else { continue };
            let Some(key) = match_selector(
                map.keys().map(String::as_str),
                &node.name,
                node.version.as_deref().unwrap_or_default(),
            )
            .map_err(|keys| Error::new("EPATCHAMBIGUOUS", keys.join(", ")))?
            else {
                continue;
            };
            if node.target.is_some()
                || node.is_top()
                || node.edges_in.is_empty()
                || node.edges_in.iter().any(|(from, name)| {
                    let edge = &tree.inventory.nodes[from].edges_out[name];
                    !resolve(Some(name), &edge.spec, Path::new(".")).is_ok_and(|arg| {
                        matches!(
                            arg.kind,
                            Kind::Tag | Kind::Version | Kind::Range | Kind::Alias
                        )
                    })
                })
            {
                return Err(Error::new("EPATCHNONREGISTRY", loc));
            }
            let file = map[key]
                .as_str()
                .ok_or_else(|| Error::new("EPATCHUNSAFE", key))?;
            let integrity = match integrities.entry(file) {
                std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
                std::collections::hash_map::Entry::Vacant(entry) => {
                    entry.insert(patch::read(&self.path, file)?.1)
                }
            };
            result.insert(loc.to_owned(), json!({"path":file,"integrity":integrity}));
            used.insert(key);
        }
        if let Some(map) = map {
            for key in map.keys().filter(|key| !used.contains(key.as_str())) {
                if self.removals.contains(parse_selector(key).0) {
                    dropped.push(key.clone());
                    continue;
                }
                if !self.allow_unused_patches {
                    return Err(Error::new("EPATCHUNUSED", key));
                }
            }
        }
        Ok(result)
    }

    pub fn resolve_patches(&self, tree: &mut Tree) -> Result<(), Error> {
        let mut dropped = Vec::new();
        let mut patches = self.patches(tree, &mut dropped)?;
        if !dropped.is_empty() {
            let root = &mut tree.inventory.nodes.get_mut("").unwrap().package;
            let map = root["patchedDependencies"].as_object_mut().unwrap();
            for key in dropped {
                map.shift_remove(&key);
            }
            if map.is_empty() {
                root.as_object_mut()
                    .unwrap()
                    .shift_remove("patchedDependencies");
            }
        }
        for (loc, node) in &mut tree.inventory.nodes {
            let pkg = node.package.as_object_mut().unwrap();
            pkg.shift_remove("patched");
            if let Some(meta) = patches.remove(loc) {
                pkg.insert("patched".into(), meta);
            }
        }
        Ok(())
    }

    pub(crate) fn verify_patches(&self, tree: &Tree) -> Result<(), Error> {
        let patches = self.patches(tree, &mut Vec::new())?;
        for (loc, node) in tree.inventory.iter() {
            if node.package.get("patched") != patches.get(loc) {
                return Err(Error::new(
                    "EPATCHINTEGRITY",
                    format!("Lockfile patch does not match project at {loc}"),
                ));
            }
        }
        Ok(())
    }

    pub(crate) fn apply_patch(&self, node: &Node, dest: &Path) -> Result<(), Error> {
        let Some(meta) = node.package.get("patched") else {
            return Ok(());
        };
        let file = meta["path"]
            .as_str()
            .ok_or_else(|| Error::new("EPATCHUNSAFE", &node.location))?;
        let (text, integrity) = patch::read(&self.path, file)?;
        if meta["integrity"] != integrity {
            return Err(Error::new("EPATCHINTEGRITY", file));
        }
        patch::apply(dest, &text)
    }
}

impl Tree {
    /// Only a transition of the public lockfile can trigger the npm shrinkwrap warning.
    /// Ignore hidden locks, whose version is intentionally pinned to 3.
    pub fn patch_upgrade_warning(&self, lock: &Value) -> Option<String> {
        let old = self.original.as_ref().map_or(3, |sw| sw.version);
        if old >= 4
            || lock["lockfileVersion"] != 4
            || !self
                .inventory
                .iter()
                .any(|(_, n)| n.package["patched"].is_object())
        {
            return None;
        }
        Some(format!("patchedDependencies requires lockfileVersion 4; upgrading the lockfile from version {old}."))
    }
}

#[derive(Debug, Default)]
pub struct PatchPolicy {
    pub lockfile_version: Option<u64>,
    pub omit_registry_resolved: bool,
}

/// Produced only when a failed patch was explicitly allowed to be skipped.
/// Capture the public lock before pruning optional or omitted physical nodes.
#[derive(Debug)]
pub struct PatchRecovery {
    pub warnings: Vec<String>,
    pub lockfile: Value,
}

impl Arborist {
    pub fn with_ignore_patch_failures(mut self, policy: PatchPolicy) -> Self {
        self.patch_policy = Some(policy);
        self
    }

    pub(crate) fn recover_patches(
        &self,
        tree: &mut Tree,
        hidden: &mut Value,
        skipped: Vec<(String, Error)>,
    ) -> Result<(), Error> {
        let policy = self.patch_policy.as_ref().expect("recovery was requested");
        let mut warnings = Vec::new();
        for (loc, error) in skipped {
            let n = tree.inventory.nodes.get_mut(&loc).expect("extracted node");
            let meta = n
                .package
                .as_object_mut()
                .unwrap()
                .shift_remove("patched")
                .unwrap();
            if let Some(record) = hidden["packages"]
                .get_mut(&loc)
                .and_then(Value::as_object_mut)
            {
                record.shift_remove("patched");
            }
            let path = meta["path"].as_str().unwrap();
            warnings.push(format!(
                "failed to apply {path} to {}: {}",
                n.name, error.message
            ));
            warnings.push(format!("{} was installed unpatched; package.json still declares this patch, so the lockfile is out of sync and `npm ci` will fail until the patch is fixed or its patchedDependencies entry is removed",n.name));
        }
        let lockfile = self.lockfile_for_install(
            tree,
            policy.lockfile_version,
            policy.omit_registry_resolved,
        )?;
        tree.patch_recovery = Some(Box::new(PatchRecovery { warnings, lockfile }));
        Ok(())
    }
}

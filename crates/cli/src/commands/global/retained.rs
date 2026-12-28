//! A named global update can replace a parent without upgrading its
//! satisfying siblings. Preserve the existing directories and local edits.
use super::{io_error, leaf_manifest};
use modpkg_arborist::{Node, Tree};
use serde_json::Value;
use std::{collections::BTreeMap, fs, path::Path};

pub(super) struct Leaf {
    version: String,
    dependencies: Value,
    hoisted: bool,
    nested: Option<(String, String)>,
}

pub(super) type Leaves = BTreeMap<String, Leaf>;

impl Leaf {
    fn matches(&self, path: &Path, name: &str) -> Result<bool, String> {
        if let Some((child, version)) = &self.nested {
            let pkg = super::plain_manifest(path, name, &self.version)?;
            let modules = path.join("node_modules");
            if !ordinary_manifest(&pkg)
                || pkg["dependencies"] != self.dependencies
                || !modules.symlink_metadata().map_err(io_error)?.is_dir()
            {
                return Ok(false);
            }
            let mut entries = fs::read_dir(&modules).map_err(io_error)?;
            let Some(entry) = entries.next().transpose().map_err(io_error)? else {
                return Ok(false);
            };
            if entry.file_name() != child.as_str() || entries.next().is_some() {
                return Ok(false);
            }
            return Ok(leaf_manifest(&entry.path(), child, version)?
                .is_some_and(|pkg| ordinary_manifest(&pkg) && pkg["dependencies"].is_null()));
        }
        Ok(
            leaf_manifest(path, name, &self.version)?.is_some_and(|pkg| {
                pkg["dependencies"] == self.dependencies
                    && (!self.hoisted || ordinary_manifest(&pkg))
            }),
        )
    }
}

// A declared registry range is not proof of how an existing directory
// was installed. Leave explicit source markers and bundled trees alone.
fn ordinary_manifest(pkg: &Value) -> bool {
    [
        "resolved",
        "_resolved",
        "_from",
        "_requested",
        "_where",
        "link",
        "inBundle",
        "bundleDependencies",
        "bundledDependencies",
        "peerDependencies",
        "optionalDependencies",
    ]
    .iter()
    .all(|field| pkg[*field].is_null())
}

fn registry_requests(tree: &Tree, node: &Node) -> bool {
    !node.edges_in.is_empty()
        && node.edges_in.iter().all(|(from, key)| {
            tree.inventory
                .get(from)
                .and_then(|owner| owner.edges_out.get(key))
                .is_some_and(|edge| {
                    edge.prod()
                        && edge.override_key.is_none()
                        && edge.raw_spec == edge.spec
                        && key == node.package_name()
                        && edge.to.as_deref() == Some(node.location.as_str())
                        && node
                            .version
                            .as_deref()
                            .is_some_and(|v| modpkg_node_semver::satisfies(v, &edge.spec))
                        && tree.edge_valid(edge)
                })
        })
}

// A physical leaf may rely on a sibling in the same node_modules.
// Preserve valid resolutions and allow one absent sibling to be filled
// from the staged tree. Never redirect a previously resolved edge.
fn stable_requests(prefix: &str, actual: &Tree, ideal: &Tree, old: &Node, new: &Node) -> bool {
    if old.edges_out.is_empty() && new.edges_out.is_empty() {
        return true;
    }
    let Some(deps) = old.package["dependencies"].as_object() else {
        return false;
    };
    if old.version != new.version
        || old.package["dependencies"] != new.package["dependencies"]
        || deps.len() != old.edges_out.len()
        || deps.len() != new.edges_out.len()
    {
        return false;
    }
    deps.iter().all(|(name, spec)| {
        let (Some(before), Some(after)) = (old.edges_out.get(name), new.edges_out.get(name)) else {
            return false;
        };
        let target = format!("{prefix}{name}");
        if after.to.as_deref() != Some(target.as_str())
            || ![before, after].iter().all(|edge| {
                edge.prod()
                    && edge.override_key.is_none()
                    && Some(edge.spec.as_str()) == spec.as_str()
                    && edge.raw_spec == edge.spec
            })
        {
            return false;
        }
        if let Some(installed) = before.to.as_deref() {
            // Both incoming requests are checked by registry_requests.
            return installed == target && actual.edge_valid(before) && ideal.edge_valid(after);
        }
        actual.edge_error(before) == Some("MISSING")
            && actual.inventory.get(&target).is_none()
            && ideal.inventory.get(&target).is_some_and(|child| {
                child.target.is_none()
                    && child.errors.is_empty()
                    && child.edges_out.is_empty()
                    && child.package["bin"].is_null()
                    && child.package["integrity"].is_string()
                    && child.package["bundleDependencies"].is_null()
                    && child.package["bundledDependencies"].is_null()
                    && registry_requests(ideal, child)
            })
    })
}

// A version conflict can put a single dependency below a retained
// sibling. Require the same physical resolution in both graphs and
// a terminal child so moving the directory cannot hide a new subtree.
fn nested_request(actual: &Tree, ideal: &Tree, old: &Node, new: &Node) -> Option<(String, String)> {
    let deps = old.package["dependencies"].as_object()?;
    if deps.len() != 1
        || old.edges_out.len() != 1
        || new.edges_out.len() != 1
        || old.version != new.version
        || old.package["dependencies"] != new.package["dependencies"]
    {
        return None;
    }
    let (key, spec) = deps.iter().next()?;
    if key.contains('/') {
        return None;
    }
    super::super::link::check(key).ok()?;
    let location = format!("{}/node_modules/{key}", old.location);
    for (tree, owner) in [(actual, old), (ideal, new)] {
        let edge = owner.edges_out.get(key)?;
        let child = tree.inventory.get(&location)?;
        if edge.to.as_deref() != Some(location.as_str())
            || spec.as_str() != Some(edge.spec.as_str())
            || child.target.is_some()
            || !child.errors.is_empty()
            || !child.edges_out.is_empty()
            || !child.package["bin"].is_null()
            || !child.package["bundleDependencies"].is_null()
            || !child.package["bundledDependencies"].is_null()
            || !registry_requests(tree, child)
        {
            return None;
        }
    }
    let version = actual.inventory.get(&location)?.version.as_ref()?;
    (Some(version) == ideal.inventory.get(&location)?.version.as_ref())
        .then(|| (key.clone(), version.clone()))
}

/// Retain only validated ordinary directories and their checked children.
pub(super) fn plan(parent: &Path, prefix: &str, actual: &Tree, ideal: &Tree) -> Option<Leaves> {
    let modules = parent.join("node_modules");
    if !modules.symlink_metadata().ok()?.is_dir() {
        return None;
    }
    let mut leaves = Leaves::new();
    let hoisted = actual
        .inventory
        .iter()
        .any(|(loc, node)| loc.starts_with(prefix) && !node.edges_out.is_empty());
    for entry in fs::read_dir(&modules).ok()? {
        let entry = entry.ok()?;
        let key = entry.file_name().into_string().ok()?;
        super::super::link::check(&key).ok()?;
        let location = format!("{prefix}{key}");
        let old = actual.inventory.get(&location)?;
        let new = ideal.inventory.get(&location)?;
        let version = old.version.as_ref()?;
        let leaf = Leaf {
            version: version.clone(),
            dependencies: old.package["dependencies"].clone(),
            hoisted,
            nested: nested_request(actual, ideal, old, new),
        };
        if old.target.is_some()
            || !old.errors.is_empty()
            || (hoisted && (!registry_requests(actual, old) || !registry_requests(ideal, new)))
            || (leaf.nested.is_none() && !stable_requests(prefix, actual, ideal, old, new))
            || !new.package["bin"].is_null()
            || new.edges_in.is_empty()
            || !new.edges_in.iter().all(|(from, name)| {
                ideal
                    .inventory
                    .get(from)
                    .and_then(|node| node.edges_out.get(name))
                    .is_some_and(|edge| edge.prod() && ideal.satisfied_by(edge, old))
            })
            || !leaf.matches(&entry.path(), &key).ok()?
        {
            return None;
        }
        leaves.insert(key, leaf);
    }
    let mut missing = None;
    for leaf in leaves.values().filter(|leaf| leaf.nested.is_none()) {
        let Some(deps) = leaf.dependencies.as_object() else {
            continue;
        };
        for name in deps.keys().filter(|key| !leaves.contains_key(*key)) {
            // Publication rechecks directory membership before moving
            // anything. A late arrival will invalidate the entire plan.
            if name.contains('/')
                || super::super::link::check(name).is_err()
                || missing.replace(name).is_some_and(|other| other != name)
                || !modules
                    .join(name)
                    .symlink_metadata()
                    .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
            {
                return None;
            }
        }
    }
    Some(leaves)
}

/// Remove only disposable staged copies, then move the original sibling
/// directories into the new tree. Keep both trees recoverable on rollback.
pub(super) fn publish(
    base: &Path,
    target: &Path,
    source: &Path,
    leaves: &Leaves,
) -> Result<(), String> {
    publish_with(base, target, source, leaves, |from, to| {
        fs::rename(from, to)
    })
}

fn publish_with(
    base: &Path,
    target: &Path,
    source: &Path,
    leaves: &Leaves,
    mut move_leaf: impl FnMut(&Path, &Path) -> std::io::Result<()>,
) -> Result<(), String> {
    let installed = target.join("node_modules");
    let staged = source.join("node_modules");
    for dir in [target, source, &installed, &staged] {
        if !dir.symlink_metadata().map_err(io_error)?.is_dir() {
            return Err("EINVALIDLOCATION: unexpected global subtree".into());
        }
    }
    let mut remaining = leaves.len();
    for entry in fs::read_dir(&installed).map_err(io_error)? {
        let entry = entry.map_err(io_error)?;
        let key = entry
            .file_name()
            .into_string()
            .map_err(|_| "EINVALIDLOCATION")?;
        let leaf = leaves.get(&key).ok_or("EEXIST: global subtree changed")?;
        if !leaf.matches(&entry.path(), &key)? {
            return Err("EEXIST: global subtree changed".into());
        }
        remaining = remaining
            .checked_sub(1)
            .ok_or("EEXIST: global subtree changed")?;
    }
    if remaining != 0 {
        return Err("ENOENT: global subtree changed".into());
    }
    for key in leaves.keys() {
        fs::remove_dir_all(staged.join(key)).map_err(io_error)?;
    }
    let backup = tempfile::tempdir_in(base).map_err(io_error)?;
    let old = backup.path().join("previous");
    fs::rename(target, &old).map_err(io_error)?;
    let mut moved = Vec::with_capacity(leaves.len());
    let mut placed = false;
    let result = (|| {
        fs::rename(source, target)?;
        placed = true;
        for key in leaves.keys() {
            let previous = old.join("node_modules").join(key);
            let current = installed.join(key);
            move_leaf(&previous, &current)?;
            moved.push((previous, current));
        }
        Ok::<_, std::io::Error>(())
    })();
    if let Err(err) = result {
        let recover = || {
            for (previous, current) in moved.into_iter().rev() {
                fs::rename(current, previous)?;
            }
            if placed {
                fs::rename(target, source)?;
            }
            fs::rename(&old, target)
        };
        if let Err(rollback) = recover() {
            return Err(format!(
                "{err}. Rollback failed ({rollback}). Recover files from {}",
                backup.keep().display()
            ));
        }
        return Err(io_error(err));
    }
    backup.close().map_err(io_error)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn same_version_cannot_authorize_a_non_registry_sibling() {
        use modpkg_arborist::{Arborist, Shrinkwrap};
        for request in [
            "^1",
            "file:../util",
            "npm:util@1",
            "https://example.test/util.tgz",
            "github:user/repo",
        ] {
            let lock = Shrinkwrap::from_json(json!({
                "lockfileVersion":3, "packages":{
                    "":{"dependencies":{"util":request}},
                    "node_modules/util":{"version":"1.0.0"}
                }
            }))
            .unwrap();
            let tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
            let node = tree.inventory.get("node_modules/util").unwrap();
            assert_eq!(registry_requests(&tree, node), request == "^1", "{request}");
        }
        for field in [
            "resolved",
            "_resolved",
            "_from",
            "_requested",
            "link",
            "inBundle",
            "bundleDependencies",
        ] {
            let mut pkg = json!({"name":"util","version":"1.0.0"});
            pkg[field] = json!("file:../util");
            assert!(!ordinary_manifest(&pkg), "{field}");
        }
    }

    #[test]
    fn nested_retention_rechecks_directory_membership_and_child_source() {
        let tmp = tempfile::tempdir().unwrap();
        let installed = tmp.path().join("keep");
        let modules = installed.join("node_modules");
        let child = modules.join("util");
        fs::create_dir_all(&child).unwrap();
        let keep = json!({"name":"keep","version":"1.0.0","dependencies":{"util":"1"}});
        fs::write(installed.join("package.json"), keep.to_string()).unwrap();
        let leaf = Leaf {
            version: "1.0.0".to_owned(),
            dependencies: keep["dependencies"].clone(),
            hoisted: true,
            nested: Some(("util".into(), "1.0.0".into())),
        };
        let mut util = json!({"name":"util","version":"1.0.0"});
        fs::write(child.join("package.json"), util.to_string()).unwrap();
        assert!(leaf.matches(&installed, "keep").unwrap());
        fs::create_dir(modules.join("extra")).unwrap();
        assert!(!leaf.matches(&installed, "keep").unwrap());
        fs::remove_dir(modules.join("extra")).unwrap();
        util["_resolved"] = json!("file:../util");
        fs::write(child.join("package.json"), util.to_string()).unwrap();
        assert!(!leaf.matches(&installed, "keep").unwrap());
        #[cfg(unix)]
        {
            let moved = tmp.path().join("moved");
            fs::rename(&child, &moved).unwrap();
            std::os::unix::fs::symlink(&moved, &child).unwrap();
            assert!(leaf.matches(&installed, "keep").is_err());
        }
    }

    #[test]
    fn changed_hoisted_request_aborts_before_moving_any_sibling() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path();
        let target = base.join("installed");
        let source = base.join("staged");
        let mut leaves = Leaves::new();
        for key in ["keep", "util"] {
            let dependencies = if key == "keep" {
                json!({"util":"1"})
            } else {
                Value::Null
            };
            leaves.insert(
                key.to_owned(),
                Leaf {
                    version: "1.0.0".to_owned(),
                    dependencies: dependencies.clone(),
                    nested: None,
                    hoisted: true,
                },
            );
            for root in [&target, &source] {
                let leaf = root.join("node_modules").join(key);
                fs::create_dir_all(&leaf).unwrap();
                let mut pkg = json!({"name":key,"version":"1.0.0","dependencies":dependencies});
                if root == &target && key == "keep" {
                    pkg["dependencies"]["util"] = json!("2");
                }
                fs::write(leaf.join("package.json"), pkg.to_string()).unwrap();
            }
        }
        let err = publish_with(base, &target, &source, &leaves, |_, _| {
            panic!("unexpected move")
        })
        .unwrap_err();
        assert!(err.contains("global subtree changed"), "{err}");
        for root in [&target, &source] {
            for key in leaves.keys() {
                assert!(
                    root.join("node_modules")
                        .join(key)
                        .join("package.json")
                        .is_file()
                );
            }
        }
    }

    #[test]
    fn failing_second_move_restores_parent_and_both_siblings() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path();
        let target = base.join("installed");
        let source = base.join("staged");
        let mut leaves = Leaves::new();
        for key in ["a", "b"] {
            leaves.insert(
                key.to_owned(),
                Leaf {
                    version: "1.0.0".to_owned(),
                    dependencies: Value::Null,
                    nested: None,
                    hoisted: false,
                },
            );
            for root in [&target, &source] {
                let leaf = root.join("node_modules").join(key);
                fs::create_dir_all(&leaf).unwrap();
                fs::write(
                    leaf.join("package.json"),
                    json!({"name":key,"version":"1.0.0"}).to_string(),
                )
                .unwrap();
            }
            fs::write(target.join("node_modules").join(key).join("edit"), key).unwrap();
        }
        fs::write(target.join("old"), "old").unwrap();
        fs::write(source.join("new"), "new").unwrap();
        let mut count = 0;
        let err = publish_with(base, &target, &source, &leaves, |from, to| {
            count += 1;
            if count == 2 {
                return Err(std::io::Error::other("failed second move"));
            }
            fs::rename(from, to)
        })
        .unwrap_err();
        assert!(err.contains("failed second move"), "{err}");
        assert_eq!(count, 2);
        assert!(target.join("old").is_file());
        assert!(!target.join("new").exists());
        assert!(source.join("new").is_file());
        for key in leaves.keys() {
            assert_eq!(
                fs::read_to_string(target.join("node_modules").join(key).join("edit")).unwrap(),
                *key
            );
        }
        assert_eq!(fs::read_dir(base).unwrap().count(), 2);
    }
}

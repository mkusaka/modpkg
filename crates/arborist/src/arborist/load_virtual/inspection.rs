//! Read-only loadVirtual.#resolveLinks for ls and query.
use super::{RootSource, VirtualLoad};
use crate::shrinkwrap::BundleInference;
use crate::{Arborist, Error, Node, Shrinkwrap, Tree};
use indexmap::IndexMap;
use modpkg_package_json::PackageJson;
use serde_json::Value;
use std::collections::HashSet;

// #resolveLinks creates the first link before assigning the normalized
// live package. Prepare both values before indexing to avoid replacing
// the root in the inventory or reading a path supplied by the lock.
pub(super) fn refresh_self_link(
    root: &mut Node,
    lock: &Shrinkwrap,
    name: Option<Value>,
) -> Result<Option<Node>, Error> {
    let first = lock.packages.iter().find(|(location, meta)| {
        !location.is_empty()
            && crate::node::truthy(&meta["link"])
            && meta["resolved"]
                .as_str()
                .is_some_and(|path| Shrinkwrap::link_target_key(path).is_empty())
    });
    let Some((location, _)) = first else {
        return Ok(None);
    };
    let snapshot = crate::link::link_node(location, root)?;
    let fields = root.package.as_object_mut().unwrap();
    fields.shift_remove("_id");
    if let Some(name) = name {
        fields.insert("name".into(), name);
    } else {
        fields.shift_remove("name");
    }
    root.manifest_name = crate::node::ManifestName::read(&root.package);
    Ok(Some(snapshot))
}

// #loadNode supplies a name for lock metadata. #resolveLinks later
// assigns a normalized manifest without that fallback, and the next
// alias sees this same manifest rather than a synthesized alias name.
fn refreshed_node(
    location: &str,
    package: Value,
    target: Option<String>,
    legacy: bool,
) -> Result<Node, Error> {
    let name = crate::node::ManifestName::read(&package);
    let mut node = Node::without_edges(location, package, target, legacy)?;
    // #resolveLinks catches failures from the package setter. It has
    // already replaced the manifest and attached every earlier edge.
    // A later alias only copies the package. Install validation still
    // goes through with_target_mode and rejects malformed declarations.
    if node.target.is_none() {
        if let Err(error) = node.inspect_as_top() {
            if error.code != "EINVALIDSPEC" {
                return Err(error);
            }
        }
    }
    node.manifest_name = name;
    name.restore(&mut node.package);
    Ok(node)
}

impl Arborist {
    /// Refresh linked members after creating the links. npm retains the
    /// link's package snapshot but resolves its version through the target.
    pub fn load_inspection_tree(
        &self,
        lock: Shrinkwrap,
        manifest: Option<Value>,
    ) -> Result<Tree, Error> {
        // #loadNode applies nameFromFolder before syncNormalize builds
        // the root ID. A supplied manifest takes precedence over the lock.
        let folder = super::virtual_root_folder(&self.path);
        self.read_disk_virtual(lock, manifest, VirtualLoad::Inspection, folder)
    }

    pub(super) fn read_disk_virtual(
        &self,
        lock: Shrinkwrap,
        manifest: Option<Value>,
        mode: VirtualLoad,
        folder: Option<String>,
    ) -> Result<Tree, Error> {
        // Only the live project can authorize these reads. Never join a
        // lock location or resolved value to the project path.
        let lock = std::sync::Arc::new(lock);
        let Some(pkg) = manifest.as_ref() else {
            let mut tree = self.read_virtual_nodes(lock, None, mode, folder, RootSource::Lock)?;
            tree.assign_record_bundles(HashSet::new());
            return Ok(tree);
        };
        // A newly added workspace has no link or package in the lock
        // yet. Its missing root request still makes the flags suspect.
        let members = if pkg.get("workspaces").is_some() {
            modpkg_map_workspaces::map_workspaces(pkg, &self.path, &[])
                .map_err(|e| Error::new(e.code, e.message))?
        } else {
            Default::default()
        };
        let source = RootSource::Live(&members);
        let mut tree = self.read_virtual_nodes(lock, manifest, mode, folder, source)?;
        let mut updates = IndexMap::new();
        if !members.is_empty() {
            let targets: HashSet<_> = tree
                .inventory
                .iter()
                .filter_map(|(_, node)| node.target.as_deref())
                .collect();
            for path in members.values() {
                let loc = path
                    .strip_prefix(&self.path)
                    .map_err(|_| Error::new("EINVALIDLOCATION", "workspace outside project"))?
                    .to_string_lossy()
                    .replace('\\', "/");
                if loc.is_empty()
                    || !targets.contains(loc.as_str())
                    || path.join("package.json").is_symlink()
                {
                    continue;
                }
                let mut pkg =
                    PackageJson::load(path).map_err(|e| Error::new("EINVALIDPACKAGEDATA", e))?;
                pkg.normalize()
                    .map_err(|e| Error::new("EINVALIDPACKAGEDATA", e))?;
                let node = refreshed_node(&loc, pkg.content, None, self.legacy_peer_deps)?;
                updates.insert(loc, node);
            }
        }
        // A direct file: dependency of a live workspace can also change
        // independently of the lock. Only the project and its validated
        // members contribute declarations, never a locked or newly read
        // file: package. Ignored legacy peers have no authorizing edge.
        let mut requested = indexmap::IndexSet::new();
        for owner in tree.root().into_iter().chain(updates.values()) {
            use crate::arborist::local::directory_request;
            let mut validated = owner.location.is_empty();
            for edge in owner.edges_out.values() {
                if edge.workspace() || edge.spec != edge.raw_spec {
                    continue;
                }
                let Some(loc) = directory_request(&owner.location, &edge.raw_spec) else {
                    continue;
                };
                // Live member edges are not yet attached to the tree.
                // A private link shadows the hoisted slot just as in
                // #resolveLinks. It cannot authorize a different target.
                let target = tree
                    .resolve(&owner.location, &edge.name)
                    .and_then(|path| tree.inventory.get(&path))
                    .and_then(|node| node.target.as_ref());
                if target != Some(&loc) || updates.contains_key(&loc) {
                    continue;
                }
                // A normal workspace without file: dependencies needs
                // no additional canonicalization during inspection.
                if !validated {
                    if self.local_path(&owner.location).is_err() {
                        break;
                    }
                    validated = true;
                }
                requested.insert(loc);
            }
        }
        for loc in requested {
            let Ok((_, path)) = self.local_path(&loc) else {
                continue;
            };
            let file = path.join("package.json");
            if !file.symlink_metadata().is_ok_and(|entry| entry.is_file()) {
                continue;
            }
            let Ok(mut pkg) = PackageJson::load(&path) else {
                continue;
            };
            if pkg.normalize().is_err() {
                continue;
            }
            let node = refreshed_node(&loc, pkg.content, None, self.legacy_peer_deps)?;
            updates.insert(loc, node);
        }
        if updates.is_empty() {
            tree.assign_record_bundles(HashSet::new());
            return Ok(tree);
        }
        // #resolveLinks constructs each link before refreshing its
        // physical target. Later aliases of the same target therefore
        // inherit the refreshed package, including indexed fields. Read
        // the manifest once and reindex only those subsequent aliases.
        let migrated = mode == VirtualLoad::Inspection
            && tree
                .original
                .as_ref()
                .is_some_and(|s| s.bundle_inference == BundleInference::Project);
        let mut seen = HashSet::new();
        let mut aliases = Vec::new();
        for link in tree.inventory.nodes.values_mut() {
            if let Some(target) = link.target.as_ref().and_then(|loc| updates.get(loc)) {
                if seen.insert(target.location.as_str()) {
                    link.version.clone_from(&target.version);
                    // v1 migration infers bundle lists before links exist.
                    // #assignBundles runs after this snapshot in npm.
                    if migrated {
                        let fields = link.package.as_object_mut().unwrap();
                        fields.shift_remove("bundleDependencies");
                    }
                } else {
                    aliases.push(refreshed_node(
                        &link.location,
                        target.package.clone(),
                        link.target.clone(),
                        self.legacy_peer_deps,
                    )?);
                }
            }
        }
        let infer = tree
            .original
            .as_ref()
            .is_some_and(|s| s.bundle_inference != BundleInference::None);
        let refreshed = if infer {
            updates.keys().cloned().collect()
        } else {
            HashSet::new()
        };
        for node in updates.into_values().chain(aliases) {
            tree.inventory.add(node);
        }
        tree.reload_edges()?;
        tree.assign_record_bundles(refreshed);
        Ok(tree)
    }
}

impl Tree {
    // load-virtual.js #assignBundles runs *after* links and live workspaces.
    // A migrated lock still needs active requests from every refreshed top.
    pub(super) fn assign_record_bundles(&mut self, mut refreshed: HashSet<String>) {
        use crate::case_insensitive_map::normalize;
        use crate::node::truthy;

        let Some(lock) = self.original.as_ref() else {
            return;
        };
        if lock.bundle_inference == BundleInference::None {
            return;
        }
        let mut inferred: IndexMap<String, Vec<String>> = IndexMap::new();
        let mut spellings = std::collections::HashMap::new();
        for (location, node) in self.inventory.iter() {
            if !truthy(&node.package["inBundle"])
                || node.target.as_deref() == Some("")
                || !lock.packages.contains_key(location)
            {
                continue;
            }
            let Some(owner) = node.in_node_modules().and_then(|p| self.inventory.get(p)) else {
                continue;
            };
            let migrated = lock.bundle_inference == BundleInference::Project;
            let live = owner.location.is_empty() || refreshed.contains(&owner.location);
            if (migrated && !live) || truthy(&owner.package["inBundle"]) {
                continue;
            }
            // Allocate a folded index only when the exact lookup fails.
            let matches = owner.edges_out.contains_key(&node.name) || {
                let keys = spellings.entry(owner.location.as_str()).or_insert_with(|| {
                    owner
                        .edges_out
                        .keys()
                        .map(|key| normalize(key))
                        .collect::<HashSet<_>>()
                });
                keys.contains(&normalize(&node.name))
            };
            if matches {
                inferred
                    .entry(owner.location.clone())
                    .or_default()
                    .push(node.name.clone());
            }
        }
        if inferred.is_empty() {
            return;
        }
        for node in self.inventory.nodes.values_mut() {
            // The first alias kept the package object from before refresh.
            // Later links share the live target's amended bundle list.
            let owner = node.target.as_ref().unwrap_or(&node.location);
            if node.target.is_some() && refreshed.remove(owner) {
                continue;
            }
            let Some(names) = inferred.get(owner) else {
                continue;
            };
            let bundles = &mut node.package["bundleDependencies"];
            if let Some(list) = bundles.as_array_mut() {
                list.extend(names.iter().cloned().map(Value::String));
            } else {
                *bundles = serde_json::json!(names);
            }
        }
    }
}

// npm/cli 7acc3775 lib/arborist/load-virtual.js #resolveLinks reads
// the target after constructing the link. A lock alone grants no access.
#[cfg(test)]
#[test]
fn inspection_refreshes_only_declared_in_project_link_targets() {
    use serde_json::json;
    use std::fs;

    let tmp = tempfile::tempdir().unwrap();
    let owner = tmp.path().join("owner");
    fs::create_dir(&owner).unwrap();
    let live = json!({"name":"owner","version":"2.0.0","dependencies":{"fresh":"1"}});
    fs::write(owner.join("package.json"), live.to_string()).unwrap();
    let project = json!({"name":"root","dependencies":{"owner":"file:owner"}});
    for (manifest, refresh) in [
        (None, false),
        (
            Some(json!({"dependencies":{"owner":"file:different"}})),
            false,
        ),
        (Some(project.clone()), true),
        (
            Some(json!({"peerDependencies":{"owner":"file:owner"}})),
            true,
        ),
        (
            Some(json!({
                "peerDependencies":{"owner":"file:owner"},
                "peerDependenciesMeta":{"owner":{"optional":true}}
            })),
            true,
        ),
        (
            Some(json!({"peerDependencies":{"owner":"file:other"}})),
            false,
        ),
        (Some(json!({"name":"root","workspaces":["owner"]})), true),
    ] {
        let lock = Shrinkwrap::from_json(json!({
            "lockfileVersion":3,
            "packages":{
                "":project,
                "owner":{"name":"owner","version":"1.0.0","dependencies":{"old":"1"}},
                "node_modules/owner":{"link":true,"resolved":"owner"},
                "node_modules/fresh":{"version":"1.0.0"},
                "node_modules/old":{"version":"1.0.0"}
            }
        }))
        .unwrap();
        let tree = Arborist::new(tmp.path())
            .load_inspection_tree(lock, manifest)
            .unwrap();
        let link = tree.inventory.get("node_modules/owner").unwrap();
        assert_eq!(link.package["version"], "1.0.0");
        let target = tree.inventory.get("owner").unwrap();
        let (version, dep) = if refresh {
            ("2.0.0", "fresh")
        } else {
            ("1.0.0", "old")
        };
        assert_eq!(link.version.as_deref(), Some(version));
        assert_eq!(target.version(), version);
        assert!(tree.edge_valid(&target.edges_out[dep]));
    }
}

#[cfg(all(test, unix))]
#[test]
fn inspection_does_not_follow_redirected_file_declarations() {
    use serde_json::json;
    use std::{fs, os::unix::fs::symlink};

    let tmp = tempfile::tempdir().unwrap();
    let project = json!({"name":"root","dependencies":{"owner":"file:owner"}});
    let actual = tmp.path().join("redirect");
    fs::create_dir(&actual).unwrap();
    let manifest = actual.join("package.json");
    fs::write(&manifest, r#"{"name":"owner","version":"2.0.0"}"#).unwrap();
    let dir = tmp.path().join("owner");
    symlink(&actual, &dir).unwrap();
    for redirect_file in [false, true] {
        if redirect_file {
            fs::remove_file(&dir).unwrap();
            fs::create_dir(&dir).unwrap();
            symlink(&manifest, dir.join("package.json")).unwrap();
        }
        let lock = Shrinkwrap::from_json(json!({
            "lockfileVersion":3,
            "packages":{
                "":project,
                "owner":{"name":"owner","version":"1.0.0"},
                "node_modules/owner":{"link":true,"resolved":"owner"}
            }
        }))
        .unwrap();
        let tree = Arborist::new(tmp.path())
            .load_inspection_tree(lock, Some(project.clone()))
            .unwrap();
        let owner = tree.inventory.get("owner").unwrap();
        assert_eq!(owner.version(), "1.0.0");
    }
}

// npm/cli 7acc3775 lib/arborist/load-virtual.js #resolveLinks.
// The first link keeps its snapshot while later aliases see the new
// manifest. npm 11.21.3 reports the live version through both links.
#[cfg(test)]
#[test]
fn inspection_updates_later_aliases_in_lock_order_and_reindexes_metadata() {
    use serde_json::json;
    use std::fs;

    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("owner");
    fs::create_dir(&dir).unwrap();
    let live = json!({"name":"owner","version":"2.0.0","license":"MIT"});
    fs::write(dir.join("package.json"), live.to_string()).unwrap();
    let project = json!({"name":"root","dependencies":{"a":"file:owner","b":"file:owner"}});
    let a = "node_modules/a";
    let b = "node_modules/b";
    for (first, next) in [(a, b), (b, a)] {
        let lock = Shrinkwrap::from_json(json!({
            "lockfileVersion":3,"packages":{
                "":project,
                "owner":{"name":"owner","version":"1.0.0","license":"ISC"},
                (first):{"link":true,"resolved":"owner"},
                (next):{"link":true,"resolved":"owner"}
            }
        }))
        .unwrap();
        let tree = Arborist::new(tmp.path())
            .load_inspection_tree(lock, Some(project.clone()))
            .unwrap();
        let initial = tree.inventory.get(first).unwrap();
        let later = tree.inventory.get(next).unwrap();
        assert_eq!(initial.package["version"], "1.0.0");
        assert_eq!(later.package["version"], "2.0.0");
        assert_eq!(initial.version.as_deref(), Some("2.0.0"));
        assert_eq!(initial.version(), "2.0.0");
        assert_eq!(initial.version(), tree.link(first).unwrap().version());
        assert_eq!(later.version, initial.version);
        assert_eq!(later.version(), initial.version());
        // npm/cli 7acc3775 lib/node.js pkgid and lib/link.js version.
        assert_eq!(initial.pkgid(), format!("{}@npm:owner@1.0.0", initial.name));
        assert_eq!(later.pkgid(), format!("{}@npm:owner@2.0.0", later.name));
        for (license, slot) in [("ISC", first), ("MIT", next)] {
            let aliases: Vec<_> = tree
                .inventory
                .query("license", Some(license))
                .filter(|node| node.target.is_some())
                .map(|node| node.location.as_str())
                .collect();
            assert_eq!(aliases, [slot]);
        }
    }
}

// npm/cli 7acc3775 lib/node.js #loadDeps: a legacy peer declaration
// creates no live edge. Never rely on the lock alone to authorize a read.
#[cfg(test)]
#[test]
fn ignored_legacy_peers_do_not_authorize_inspection_refreshes() {
    use serde_json::json;
    use std::fs;

    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("owner");
    fs::create_dir(&dir).unwrap();
    let live = json!({"name":"owner","version":"2.0.0"});
    fs::write(dir.join("package.json"), live.to_string()).unwrap();
    let project = json!({"name":"root","peerDependencies":{"owner":"file:owner"}});
    let lock = Shrinkwrap::from_json(json!({
        "lockfileVersion":3,"packages":{
            "":project,
            "owner":{"name":"owner","version":"1.0.0"},
            "node_modules/owner":{"link":true,"resolved":"owner"}
        }
    }))
    .unwrap();
    let tree = Arborist::new(tmp.path())
        .with_legacy_peer_deps(true)
        .load_inspection_tree(lock, Some(project))
        .unwrap();
    assert_eq!(tree.inventory.get("owner").unwrap().version(), "1.0.0");
}

// npm/cli 7acc3775 load-virtual.js #loadFromShrinkwrap and node.js _loadDeps.
// Initial parentage controls dev edges. Final parentage controls metadata.
#[cfg(test)]
#[test]
fn inspection_uses_the_parent_present_at_virtual_node_creation() {
    use serde_json::json;

    let slot = "node_modules/outer/node_modules/inner";
    for order in ["missing", "before", "after"] {
        let root = json!({"name":"root"});
        let mut packages = json!({"":root});
        if order == "before" {
            packages["node_modules/outer"] = json!({"version":"1.0.0"});
        }
        packages[slot] = json!({
            "version":"1.0.0","dependencies":{"tool":"1"},"devDependencies":{"tool":"2"}
        });
        if order == "after" {
            packages["node_modules/outer"] = json!({"version":"1.0.0"});
        }
        packages["node_modules/tool"] = json!({"version":"2.0.0"});
        let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":packages})).unwrap();
        let ordinary = Arborist::load_from_shrinkwrap(lock.clone(), None).unwrap();
        let edges = &ordinary.inventory.get(slot).unwrap().edges_out;
        assert_eq!(edges["tool"].kind, crate::EdgeType::Prod);
        for manifest in [None, Some(root.clone())] {
            let tree = Arborist::new(".")
                .load_inspection_tree(lock.clone(), manifest)
                .unwrap();
            let edge = &tree.inventory.get(slot).unwrap().edges_out["tool"];
            assert_eq!(edge.dev(), order != "before");
            assert_eq!(tree.edge_valid(edge), order != "before");
            let table = tree.lockfile_v3().unwrap();
            let row = &table["packages"][slot];
            assert_eq!(row.get("devDependencies").is_some(), order == "missing");
        }
    }
}

// npm/cli@7acc3775 lib/arborist/load-virtual.js #loadNode and lib/node.js
// #loadDepType enumerate array indexes too. A later parent cannot undo an
// earlier dev edge or suppress validation of a malformed dev request.
#[cfg(test)]
#[test]
fn virtual_dev_arrays_observe_parent_insertion_order() {
    use serde_json::json;

    let parent = "node_modules/a";
    let child = "node_modules/a/node_modules/b";
    for early in [false, true] {
        for dev in [json!(["1", "2"]), json!([42])] {
            let mut packages = json!({"":{"name":"root"}});
            if early {
                packages[parent] = json!({"version":"1.0.0"});
            }
            packages[child] = json!({"version":"1.0.0","devDependencies":dev});
            if !early {
                packages[parent] = json!({"version":"1.0.0"});
            }
            let data = json!({"lockfileVersion":3,"packages":packages});
            let lock = Shrinkwrap::from_json(data).unwrap();
            let strict = Arborist::load_from_shrinkwrap(lock.clone(), None).unwrap();
            assert!(strict.inventory.get(child).unwrap().edges_out.is_empty());
            let result = Arborist::new(".").load_inspection_tree(lock, None);
            if !early && dev[0] == 42 {
                assert_eq!(result.unwrap_err().code, "EINVALIDSPEC");
                continue;
            }
            let tree = result.unwrap();
            let edges = &tree.inventory.get(child).unwrap().edges_out;
            if early {
                assert!(edges.is_empty());
            } else {
                assert!(edges["0"].dev() && edges["1"].dev());
                assert_eq!(edges["0"].spec, "1");
                assert_eq!(edges["1"].spec, "2");
            }
        }
    }
}

// npm/cli 7acc3775 lib/arborist/load-virtual.js #loadNode and #loadLink.
// Folder inference must happen before the link copies the target package.
#[cfg(test)]
#[test]
fn inspection_infers_falsy_scoped_names_before_linking() {
    use serde_json::json;

    let target = "packages/@scope/foo";
    let slot = "node_modules/@scope/foo";
    let alias = "node_modules/alias";
    for name in [
        json!(""),
        json!(false),
        json!(0),
        Value::Null,
        json!("real"),
    ] {
        let lock = Shrinkwrap::from_json(json!({
            "lockfileVersion":3,"packages":{
                "":{"name":"root","dependencies":{"alias":"file:packages/@scope/foo"}},
                (target):{"name":name,"version":"1.0.0"},
                (slot):{"name":name,"version":"1.0.0"},
                (alias):{"link":true,"resolved":target}
            }
        }))
        .unwrap();
        let tree = Arborist::new(".").load_inspection_tree(lock, None).unwrap();
        let expected = if name == "real" { "real" } else { "@scope/foo" };
        for location in [slot, target, alias] {
            let node = tree.inventory.get(location).unwrap();
            assert_eq!(node.package_name(), expected);
            assert_eq!(node.declared_name(), Some(expected));
        }
        let link = tree.inventory.get(alias).unwrap();
        assert_eq!(link.pkgid(), format!("alias@npm:{expected}@1.0.0"));
        let original = tree.original.as_ref().unwrap();
        assert_eq!(original.packages[target]["name"], name);
    }
}

// npm/cli 7acc3775 lib/node.js set root and load-virtual.js #resolveLinks.
// The physical subtree can live under the target, never under the link.
#[cfg(test)]
#[test]
fn inspection_drops_shadowed_physical_children_of_virtual_links() {
    use serde_json::json;

    let alias = "node_modules/alias";
    let physical = "foo/node_modules/dep";
    let sibling = "node_modules/alias-extra";
    for extra in [
        "node_modules/dep",
        "node_modules/dep/node_modules/kid",
        "node_modules/@scope/dep",
        "other/node_modules/dep",
    ] {
        let shadow = format!("{alias}/{extra}");
        let lock = Shrinkwrap::from_json(json!({
            "lockfileVersion":3,"packages":{
                "":{"name":"root","dependencies":{"alias":"file:foo"}},
                "foo":{"version":"1.0.0","dependencies":{"dep":"1"}},
                (alias):{"link":true,"resolved":"foo"},
                (physical):{"version":"1.0.0"},
                (sibling):{"version":"1.0.0"},
                (shadow.clone()):{"version":"2.0.0"}
            }
        }))
        .unwrap();
        let tree = Arborist::new(".").load_inspection_tree(lock, None).unwrap();
        assert!(tree.inventory.get(&shadow).is_none());
        assert!(tree.inventory.get(sibling).is_some());
        let target = tree.inventory.get("foo").unwrap();
        assert_eq!(target.edges_out["dep"].to.as_deref(), Some(physical));
        let original = tree.original.as_ref().unwrap();
        assert!(original.packages.contains_key(&shadow));
    }
}

// npm/cli 7acc3775 lib/node.js set root and lib/case-insensitive-map.js.
// The old child loses the descendants attached at replacement time.
#[cfg(test)]
#[test]
fn inspection_replaces_case_variants_without_losing_later_orphans() {
    use serde_json::json;

    for (first, last) in [("a", "A"), ("A", "a"), ("foo", "ＦＯＯ"), ("@s/d", "@S/D")] {
        let old = format!("node_modules/{first}");
        let new = format!("node_modules/{last}");
        let child = format!("{old}/node_modules/child");
        for early in [false, true] {
            let mut packages = json!({
                "":{"name":"root","dependencies":{(first):"*"}},
                (old.clone()):{"version":"1.0.0"}
            });
            let meta = json!({
                "version":"1.0.0","dependencies":{"tool":"1"},"devDependencies":{"tool":"2"}
            });
            if early {
                packages[child.as_str()] = meta.clone();
            }
            packages[new.as_str()] = json!({"version":"2.0.0"});
            if !early {
                packages[child.as_str()] = meta;
            }
            let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":packages}));
            let tree = Arborist::new(".")
                .load_inspection_tree(lock.unwrap(), None)
                .unwrap();
            assert!(tree.inventory.get(&old).is_none());
            assert_eq!(tree.inventory.get(&child).is_none(), early);
            if !early {
                let orphan = tree.inventory.get(&child).unwrap();
                let edge = &orphan.edges_out["tool"];
                assert!(edge.dev());
                assert_eq!(edge.spec, "2");
            }
            let edge = &tree.root().unwrap().edges_out[first];
            assert_eq!(edge.to.as_deref(), Some(new.as_str()));
            assert_eq!(tree.inventory.get(&new).unwrap().edges_in.len(), 1);
        }
    }
}

// npm/cli@7acc3775 lib/node.js root and _loadDeps. A child created
// before eviction ignores its dev spec. A surviving orphan validates it.
#[cfg(test)]
#[test]
fn only_a_surviving_virtual_orphan_validates_its_dev_request() {
    use serde_json::json;

    let child = "node_modules/a/node_modules/child";
    for early in [false, true] {
        let mut packages = json!({"":{},"node_modules/a":{"version":"1.0.0"}});
        let meta = json!({"version":"1.0.0","devDependencies":{"tool":42}});
        if early {
            packages[child] = meta.clone();
        }
        packages["node_modules/A"] = json!({"version":"2.0.0"});
        if !early {
            packages[child] = meta;
        }
        let data = json!({"lockfileVersion":3,"packages":packages});
        let lock = Shrinkwrap::from_json(data).unwrap();
        let result = Arborist::new(".").load_inspection_tree(lock, None);
        if early {
            assert!(result.unwrap().inventory.get(child).is_none());
        } else {
            assert_eq!(result.unwrap_err().code, "EINVALIDSPEC");
        }
    }
}

// npm/cli 7acc3775 lib/arborist/load-virtual.js #resolveLinks, lib/node.js
// package setter and lib/inventory.js add. An unnamed live manifest does
// not inherit the folder name supplied for the lockfile node.
#[test]
fn refreshed_target_and_later_alias_keep_falsy_manifest_names() {
    use serde_json::json;
    use std::fs;

    for (workspace, live) in [
        (true, json!({"version":"2.0.0"})),
        (false, json!({"version":"2.0.0"})),
        (false, json!({"name":null,"version":"2.0.0"})),
        (false, json!({"name":"","version":"2.0.0"})),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("owner");
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("package.json"), live.to_string()).unwrap();
        let root = if workspace {
            json!({"name":"root","workspaces":["owner"]})
        } else {
            json!({"name":"root","dependencies":{"owner":"file:owner"}})
        };
        let lock = Shrinkwrap::from_json(json!({
            "lockfileVersion":3,"packages":{
                "":root,
                "owner":{"name":"owner","version":"1.0.0"},
                "node_modules/owner":{"link":true,"resolved":"owner"},
                "node_modules/alias":{"link":true,"resolved":"owner"}
            }
        }))
        .unwrap();
        let tree = Arborist::new(tmp.path())
            .load_inspection_tree(lock, Some(root))
            .unwrap();
        let owner = tree.inventory.get("owner").unwrap();
        let first = tree.inventory.get("node_modules/owner").unwrap();
        let alias = tree.inventory.get("node_modules/alias").unwrap();
        // The first link kept the locked package. Only that node
        // still has a name matching the original workspace edge.
        assert_eq!(tree.is_workspace(first), workspace);
        assert!(!tree.is_workspace(owner));
        assert!(!tree.is_workspace(alias));
        // npm/cli 7acc3775 lib/query-selector-all.js .workspace checks
        // each node's own package name, not just the link destination.
        let matches = tree.query_selector_all(".workspace", "").unwrap();
        assert_eq!(matches.len(), usize::from(workspace));
        if workspace {
            assert_eq!(matches[0].node.location, "node_modules/owner");
        }
        assert_eq!(first.declared_name(), Some("owner"));
        assert_eq!(first.pkgid(), "owner@1.0.0");
        for node in [owner, alias] {
            assert_eq!(node.package.get("name"), live.get("name"));
            assert_eq!(node.declared_name(), live["name"].as_str());
            assert!(node.package.get("_id").is_none());
            assert_eq!(node.version.as_deref(), Some("2.0.0"));
        }
        assert_eq!(alias.pkgid(), "alias@2.0.0");
        if live.get("name").is_none() {
            let mut unnamed = tree.inventory.query("packageName", None);
            assert_eq!(unnamed.next().unwrap().location, alias.location);
            assert!(unnamed.next().is_none());
        }
    }
}

// npm/cli 7acc3775 test/arborist/load-virtual.js "load a tree where
// package.json edited", extended to a renamed workspace in the same
// directory. The link keeps its locked name and follows the live version.
#[cfg(test)]
#[test]
fn workspace_renames_refresh_root_requests_and_invalidate_locked_flags() {
    use serde_json::json;
    use std::fs;

    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path();
    let member = path.join("packages/lib");
    fs::create_dir_all(&member).unwrap();
    let root = json!({"name":"root","workspaces":["packages/*"]});
    let data = json!({
        "lockfileVersion":3,
        "packages":{
            "":root,
            "packages/lib":{"name":"lib","version":"1.0.0"},
            "node_modules/lib":{"link":true,"resolved":"packages/lib"}
        }
    });
    fs::write(path.join("package.json"), root.to_string()).unwrap();
    fs::write(path.join("package-lock.json"), data.to_string()).unwrap();
    let arb = Arborist::new(path);
    for name in ["lib", "other", "LIB", "@scope/lib"] {
        let live = json!({"name":name,"version":"2.0.0"});
        fs::write(member.join("package.json"), live.to_string()).unwrap();
        let lock = Shrinkwrap::from_json(data.clone()).unwrap();
        for tree in [
            arb.load_virtual(),
            arb.load_inspection_tree(lock, Some(root.clone())),
        ] {
            let tree = tree.unwrap();
            let edges = &tree.root().unwrap().edges_out;
            assert_eq!(edges.len(), 1);
            let edge = &edges[name];
            assert!(edge.workspace());
            let linked = name.eq_ignore_ascii_case("lib");
            assert_eq!(edge.to.as_deref(), linked.then_some("node_modules/lib"));
            assert_eq!(tree.flags_suspect(true).unwrap(), name != "lib");
            let link = tree.inventory.get("node_modules/lib").unwrap();
            assert_eq!(link.package_name(), "lib");
            assert_eq!(link.version(), "2.0.0");
            assert_eq!(tree.is_workspace(link), linked);
            let target = tree.inventory.get("packages/lib").unwrap();
            assert_eq!(target.package_name(), name);
            assert_eq!(tree.is_workspace(target), linked);
        }
        let pinned = arb.load_virtual_for_install().unwrap();
        assert!(pinned.root().unwrap().edges_out["lib"].workspace());
    }
}

// npm/cli 7acc3775 load-virtual.js setWorkspaces runs before
// #checkRootEdges, even when none of the new members have lock records.
#[cfg(test)]
#[test]
fn new_workspace_requests_do_not_require_an_existing_link_target() {
    use serde_json::json;
    use std::fs;

    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path();
    let member = path.join("packages/new");
    fs::create_dir_all(&member).unwrap();
    let root = json!({"name":"root","workspaces":["packages/*"]});
    fs::write(path.join("package.json"), root.to_string()).unwrap();
    fs::write(member.join("package.json"), r#"{"name":"new"}"#).unwrap();
    let arb = Arborist::new(path);
    for old in [false, true] {
        let mut packages = json!({"":root});
        if old {
            packages["packages/old"] = json!({"name":"old","version":"1.0.0"});
            packages["node_modules/old"] = json!({"link":true,"resolved":"packages/old"});
        }
        let data = json!({"lockfileVersion":3,"packages":packages});
        fs::write(path.join("package-lock.json"), data.to_string()).unwrap();
        let tree = arb.load_virtual().unwrap();
        let edges = &tree.root().unwrap().edges_out;
        assert_eq!(edges.len(), 1);
        assert!(edges["new"].workspace() && edges["new"].missing());
        assert!(tree.inventory.get("packages/new").is_none());
        assert!(tree
            .query_selector_all(":missing.workspace", "")
            .unwrap()
            .is_empty());
        assert!(tree.flags_suspect(true).unwrap());
        if old {
            assert!(tree.virtual_flags().unwrap()["node_modules/old"].extraneous);
        }
    }
}

// npm/cli 7acc3775 lib/arborist/load-virtual.js #resolveLinks and
// lib/node.js root setter. Verified with npm 11.21.3 loadVirtual().
#[test]
fn inspection_resolves_link_collisions_after_physical_children() {
    use serde_json::json;

    for reverse in [false, true] {
        for first_link in [false, true] {
            let mut packages = json!({
                "":{"name":"root","dependencies":{"foo":"*"}},
                "packages/one":{"name":"foo","version":"1.0.0"},
                "packages/two":{"name":"foo","version":"2.0.0"}
            });
            let second = json!({"link":true,"resolved":"packages/two"});
            if reverse {
                packages["node_modules/Foo"] = second.clone();
            }
            packages["node_modules/foo"] = if first_link {
                json!({"link":true,"resolved":"packages/one"})
            } else {
                json!({"version":"1.0.0"})
            };
            packages["node_modules/foo/node_modules/child"] = json!({"version":"1.0.0"});
            if !reverse {
                packages["node_modules/Foo"] = second;
            }
            let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":packages}));
            let tree = Arborist::new(".")
                .load_inspection_tree(lock.unwrap(), None)
                .unwrap();
            let (winner, target) = if reverse && first_link {
                ("node_modules/foo", "packages/one")
            } else {
                ("node_modules/Foo", "packages/two")
            };
            assert_eq!(tree.inventory.nodes.len(), 4);
            let edge = &tree.root().unwrap().edges_out["foo"];
            assert_eq!(edge.to.as_deref(), Some(winner));
            let link = tree.inventory.get(winner).unwrap();
            assert_eq!(link.target.as_deref(), Some(target));
        }
    }
}

// npm/cli 7acc3775 load-virtual.js setWorkspaces and #checkRootEdges.
// npm 11.21.3 leaves the former target in inventory but marks it and
// its unrequested link extraneous when the final member disappears.
#[cfg(test)]
#[test]
fn inspection_discards_the_last_missing_workspace_request() {
    use serde_json::json;
    use std::fs;

    let tmp = tempfile::tempdir().unwrap();
    let root = json!({"name":"root","workspaces":["packages/*"]});
    let link = "node_modules/member";
    let target = "packages/member";
    fs::write(tmp.path().join("package.json"), root.to_string()).unwrap();
    let lock = Shrinkwrap::from_json(json!({
        "lockfileVersion":3,"packages":{
            "":root,
            (target):{"name":"member","version":"1.0.0"},
            (link):{"link":true,"resolved":target}
        }
    }))
    .unwrap();
    let arb = Arborist::new(tmp.path());
    let tree = arb.load_inspection_tree(lock.clone(), Some(root)).unwrap();
    assert!(tree.root().unwrap().edges_out.is_empty());
    let owner = tree.root().unwrap();
    assert!(owner.workspaces(tmp.path()).is_none());
    let mut warnings = Vec::new();
    let members = tree.workspace_nodes(owner, &["a", "b"], |_, msg| {
        warnings.push(msg.to_owned());
    });
    assert!(members.is_empty());
    assert_eq!(warnings, ["filter set, but no workspaces present"]);
    assert!(tree.flags_suspect(true).unwrap());
    let flags = tree.virtual_flags().unwrap();
    assert!(flags[link].extraneous && flags[target].extraneous);
    // Without a supplied manifest, modpkg keeps its snapshot and does
    // not authorize a workspace scan using lock metadata alone.
    let pinned = arb.load_inspection_tree(lock, None).unwrap();
    assert!(pinned.root().unwrap().edges_out["member"].workspace());
    assert!(!pinned.flags_suspect(true).unwrap());
}

// npm/cli 7acc3775 load-virtual.js #resolveLinks and node.js set package.
// npm 11.21.3 preserves the prefix of live edges after a bad spec.
#[cfg(test)]
#[test]
fn live_workspace_refresh_keeps_edges_created_before_a_bad_spec() {
    use serde_json::json;
    use std::fs;

    let tmp = tempfile::tempdir().unwrap();
    let root = json!({"name":"root","workspaces":["packages/*"]});
    let target = "packages/member";
    let path = tmp.path().join(target);
    fs::create_dir_all(&path).unwrap();
    fs::write(tmp.path().join("package.json"), root.to_string()).unwrap();
    for bad in [json!(null), json!(23), json!(false), json!({})] {
        let live = json!({
            "name":"member","version":"2.0.0","dependencies":{"a":"1","x":bad,"b":"1"}
        });
        fs::write(path.join("package.json"), live.to_string()).unwrap();
        let lock = Shrinkwrap::from_json(json!({
            "lockfileVersion":3,"packages":{
                "":root,
                (target):{"name":"member","version":"1.0.0","dependencies":{"old":"1"}},
                "node_modules/alias":{"link":true,"resolved":target},
                "node_modules/member":{"link":true,"resolved":target}
            }
        }))
        .unwrap();
        let tree = Arborist::new(tmp.path())
            .load_inspection_tree(lock, Some(root.clone()))
            .unwrap();
        let node = tree.inventory.get(target).unwrap();
        assert_eq!(node.version(), "2.0.0");
        assert_eq!(node.package["dependencies"], live["dependencies"]);
        assert_eq!(node.edges_out.len(), 1);
        assert!(node.edges_out.contains_key("a"));
        let alias = tree.inventory.get("node_modules/member").unwrap();
        assert!(alias.edges_out.is_empty());
        assert_eq!(alias.version(), "2.0.0");
        assert_eq!(Node::new(target, live).unwrap_err().code, "EINVALIDSPEC");
    }
}

// npm/cli 7acc3775 #resolveLinks. npm 11.21.3 refreshes a member's
// live file: dependency in both private and hoisted slots. Only its
// target receives the new manifest; the first Link keeps its snapshot.
#[cfg(test)]
#[test]
fn inspection_refreshes_workspace_file_links_from_live_declarations() {
    use serde_json::json;
    use std::fs;

    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path();
    let member = "packages/a";
    let root = json!({"name":"root","workspaces":[member]});
    fs::create_dir_all(path.join(member)).unwrap();
    fs::create_dir(path.join("lib")).unwrap();
    let live = json!({"name":"lib","version":"2.0.0","dependencies":{"fresh":"2"}});
    fs::write(path.join("lib/package.json"), live.to_string()).unwrap();
    let arb = Arborist::new(path);
    for field in [
        "dependencies",
        "optionalDependencies",
        "devDependencies",
        "peerDependencies",
    ] {
        let data = json!({"name":"a","version":"1.0.0",(field):{"lib":"file:../../lib"}});
        fs::write(path.join(member).join("package.json"), data.to_string()).unwrap();
        for link in ["node_modules/lib", "packages/a/node_modules/lib"] {
            let lock = Shrinkwrap::from_json(json!({
                "lockfileVersion":3,"packages":{
                    "":root,
                    (member):{"name":"a","version":"1.0.0"},
                    "node_modules/a":{"link":true,"resolved":member},
                    "lib":{"name":"lib","version":"1.0.0"},
                    (link):{"link":true,"resolved":"lib"}
                }
            }))
            .unwrap();
            let tree = arb.load_inspection_tree(lock, Some(root.clone())).unwrap();
            let owner = tree.inventory.get(member).unwrap();
            let edge = &owner.edges_out["lib"];
            assert_eq!(edge.to.as_deref(), Some(link));
            assert!(tree.edge_valid(edge));
            let target = tree.inventory.get("lib").unwrap();
            assert_eq!(target.version(), "2.0.0");
            assert_eq!(target.edges_out["fresh"].spec, "2");
            let alias = tree.inventory.get(link).unwrap();
            assert_eq!(alias.version(), "2.0.0");
            assert_eq!(alias.package["version"], "1.0.0");
        }
    }
}

// The project must still name the workspace, the live member must
// declare the exact local directory and its resolved Link must agree.
// Neither a locked spec nor an unrelated hoisted Link authorizes a read.
#[cfg(test)]
#[test]
fn workspace_file_inspection_requires_an_exact_live_request_and_slot() {
    use serde_json::json;
    use std::fs;

    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path();
    let root = json!({"name":"root","workspaces":["packages/a"]});
    let request = json!({"name":"a","dependencies":{"lib":"file:../../lib"}});
    fs::create_dir_all(path.join("packages/a")).unwrap();
    fs::create_dir(path.join("lib")).unwrap();
    let fresh = json!({"name":"lib","version":"2.0.0"});
    fs::write(path.join("lib/package.json"), fresh.to_string()).unwrap();
    for (manifest, live, shadowed) in [
        (root.clone(), json!({"name":"a"}), false),
        (root.clone(), request.clone(), true),
        (json!({"name":"root"}), request.clone(), false),
    ] {
        fs::write(path.join("packages/a/package.json"), live.to_string()).unwrap();
        let mut packages = json!({
            "":root,
            "packages/a":request,
            "node_modules/a":{"link":true,"resolved":"packages/a"},
            "lib":{"name":"lib","version":"1.0.0"},
            "node_modules/lib":{"link":true,"resolved":"lib"}
        });
        if shadowed {
            packages["other"] = json!({"name":"lib","version":"3.0.0"});
            packages["packages/a/node_modules/lib"] = json!({"link":true,"resolved":"other"});
        }
        let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":packages}));
        let tree = Arborist::new(path)
            .load_inspection_tree(lock.unwrap(), Some(manifest))
            .unwrap();
        assert_eq!(tree.inventory.get("lib").unwrap().version(), "1.0.0");
    }
}

// npm/cli@7acc3775 lib/arborist/load-virtual.js #loadLink, lib/link.js
// [_loadDeps]. A link without a package parent cannot enable target dev edges.
#[cfg(test)]
#[test]
fn virtual_alias_uses_target_parent_for_dev_validation() {
    use serde_json::json;
    use std::fs;

    for target in ["node_modules/leaf", "packages/leaf"] {
        let tmp = tempfile::tempdir().unwrap();
        let root = json!({"name":"root"});
        let mut packages = json!({
            "":root,"aliases/slot":{"link":true,"resolved":target}
        });
        packages[target] = json!({
            "name":"leaf","version":"1.0.0",
            "devDependencies":{"skip":42},"dependencies":{"keep":"1"}
        });
        let data = json!({"lockfileVersion":3,"requires":true,"packages":packages});
        fs::write(tmp.path().join("package.json"), root.to_string()).unwrap();
        fs::write(tmp.path().join("package-lock.json"), data.to_string()).unwrap();
        let arb = Arborist::new(tmp.path());
        let lock = Shrinkwrap::from_json(data).unwrap();
        assert!(Arborist::load_from_shrinkwrap(lock.clone(), None).is_err());
        let inspection = arb.load_inspection_tree(lock, Some(root));
        for result in [inspection, arb.load_virtual()] {
            if target == "packages/leaf" {
                assert_eq!(result.unwrap_err().code, "EINVALIDSPEC");
                continue;
            }
            let tree = result.unwrap();
            let link = tree.link("aliases/slot").unwrap();
            assert!(link.node().edges_out.is_empty());
            assert_eq!(link.target().location, target);
            assert_eq!(link.target().edges_out.len(), 1);
            assert_eq!(link.target().edges_out["keep"].spec, "1");
        }
    }
}

// npm/cli@7acc3775 lib/arborist/load-virtual.js #resolveLinks. When the
// target is the live root, only the first snapshot retains the folder ID.
#[cfg(test)]
#[test]
fn self_link_refresh_restores_live_root_name_after_first_snapshot() {
    use serde_json::json;
    use std::fs;

    for mut root in [json!({}), json!({"name":null}), json!({"name":""})] {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("project");
        fs::create_dir(&dir).unwrap();
        root["version"] = json!("1.0.0");
        root["dependencies"] = json!({"first":"file:.","second":"file:."});
        let data = json!({"lockfileVersion":3,"requires":true,"packages":{
            "":root,"node_modules/first":{"link":true,"resolved":""},
            "node_modules/second":{"link":true,"resolved":"."}
        }});
        fs::write(dir.join("package.json"), root.to_string()).unwrap();
        fs::write(dir.join("package-lock.json"), data.to_string()).unwrap();
        let arb = Arborist::new(&dir);
        let lock = Shrinkwrap::from_json(data).unwrap();
        let inspection = arb.load_inspection_tree(lock, Some(root.clone())).unwrap();
        for tree in [inspection, arb.load_virtual().unwrap()] {
            let first = tree.link("node_modules/first").unwrap();
            let second = tree.link("node_modules/second").unwrap();
            assert_eq!(first.package()["name"], "project");
            assert_eq!(first.package()["_id"], "project@1.0.0");
            assert_eq!(first.target().name, "project");
            assert_eq!(first.target().package, root);
            let display = first.target().inspection_manifest(&dir, true).unwrap();
            assert_eq!(display.get("name"), root.get("name"));
            assert!(display.get("_id").is_none());
            assert_eq!(second.package(), &root);
        }
    }
}

// npm/cli@7acc3775 lib/arborist/load-virtual.js #loadNode and lib/node.js
// pkgid keep a root's install name distinct from its display name.
#[cfg(test)]
#[test]
fn inspection_indexes_root_folder_but_displays_the_declared_package() {
    use serde_json::json;

    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("@scope").join("folder");
    std::fs::create_dir_all(&dir).unwrap();
    let root = json!({"name":"published","version":"1.0.0"});
    let data = json!({"lockfileVersion":3,"packages":{"":root}});
    let arb = Arborist::new(&dir);
    for manifest in [None, Some(root)] {
        let lock = Shrinkwrap::from_json(data.clone()).unwrap();
        let tree = arb.load_inspection_tree(lock, manifest).unwrap();
        let node = tree.root().unwrap();
        assert_eq!(node.name, "@scope/folder");
        assert_eq!(node.project_name(&dir), "published");
        assert_eq!(node.pkgid(), "published@1.0.0");
        assert_eq!(node.package["_id"], "published@1.0.0");
        let slots = tree.inventory.query("name", Some("@scope/folder"));
        let names = tree.inventory.query("packageName", Some("published"));
        assert_eq!(slots.count(), 1);
        assert_eq!(names.count(), 1);
    }
}

// npm/cli@7acc3775 lib/arborist/index.js [setWorkspaces] only assigns a
// nonempty discovery. An explicit Node.workspaces = new Map() is distinct.
#[cfg(test)]
#[test]
fn virtual_empty_discovery_differs_from_an_assigned_empty_map() {
    use serde_json::json;
    use std::fs;

    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let root = json!({"name":"root","workspaces":["packages/*"]});
    let data = json!({"lockfileVersion":3,"packages":{"":root}});
    fs::write(dir.join("package.json"), root.to_string()).unwrap();
    fs::write(dir.join("package-lock.json"), data.to_string()).unwrap();
    let mut tree = Arborist::new(dir).load_virtual().unwrap();
    assert!(tree.root().unwrap().workspaces(dir).is_none());
    tree.set_workspaces(Default::default(), dir).unwrap();
    assert!(tree.root().unwrap().workspaces(dir).unwrap().is_empty());
}

// npm/cli@7acc3775 lib/arborist/load-virtual.js calls setWorkspaces on
// the live root before assertRootOverrides. An obsolete workspace name
// cannot create a direct dependency conflict, even during initial loading.
#[cfg(test)]
#[test]
fn removed_workspace_override_never_applies_to_a_stale_slot() {
    use serde_json::json;
    use std::fs;

    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let mut root = json!({"name":"root","workspaces":["ws"]});
    let data = json!({"lockfileVersion":3,"requires":true,"packages":{
        "":root,"ws":{"version":"1.0.0","dependencies":{"arg":"4.1.2"}},
        "node_modules/ws":{"link":true,"resolved":"ws"},
        "node_modules/arg":{"version":"4.1.3"}
    }});
    root["overrides"] = json!({"ws@^2":{"arg":"4.1.3"}});
    fs::write(dir.join("package.json"), root.to_string()).unwrap();
    fs::write(dir.join("package-lock.json"), data.to_string()).unwrap();
    let arb = Arborist::new(dir);
    for renamed in [false, true] {
        if renamed {
            let live = json!({
                "name":"other","version":"1.0.0","dependencies":{"arg":"4.1.2"}
            });
            fs::create_dir(dir.join("ws")).unwrap();
            fs::write(dir.join("ws/package.json"), live.to_string()).unwrap();
        }
        let lock = Shrinkwrap::from_json(data.clone()).unwrap();
        let inspection = arb.load_inspection_tree(lock, Some(root.clone())).unwrap();
        for tree in [inspection, arb.load_virtual().unwrap()] {
            let edges = &tree.root().unwrap().edges_out;
            assert!(!edges.contains_key("ws"));
            assert_eq!(edges.contains_key("other"), renamed);
            let ws = tree.inventory.get("ws").unwrap();
            assert_eq!(ws.edges_out["arg"].spec, "4.1.2");
            assert!(tree.flags_suspect(true).unwrap());
        }
    }
}

// npm/cli 7acc3775 lib/arborist/load-virtual.js #resolveLinks precedes
// #assignBundles. npm 11.21.3 uses the refreshed top's active requests,
// even for development edges absent from the v1 requires table.
#[cfg(test)]
#[test]
fn migrated_link_bundles_follow_the_live_target_requests() {
    use serde_json::json;
    use std::fs;

    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let root = json!({"name":"root","dependencies":{"host":"file:lib"}});
    fs::write(dir.join("package.json"), root.to_string()).unwrap();
    fs::create_dir(dir.join("lib")).unwrap();
    let input = json!({"lockfileVersion":1,"requires":true,"dependencies":{
        "host":{"version":"file:lib","requires":{"foo":"1"},"dependencies":{
            "foo":{"version":"1.0.0","bundled":true},
            "bar":{"version":"1.0.0","bundled":true}
        }}
    }});
    // Without a readable package.json the link still shares the lock
    // target, including any inferred list on an original v1 document.
    for version in [1, 2, 3] {
        let mut document = input.clone();
        document["lockfileVersion"] = json!(version);
        fs::write(dir.join("package-lock.json"), document.to_string()).unwrap();
        let lock = Shrinkwrap::load_for_inspection(dir).unwrap();
        let tree = Arborist::new(dir)
            .load_inspection_tree(lock, Some(root.clone()))
            .unwrap();
        for location in ["lib", "node_modules/host"] {
            let node = tree.inventory.get(location).unwrap();
            if version == 1 {
                assert_eq!(node.package["bundleDependencies"], json!(["foo"]));
            } else {
                assert!(node.package.get("bundleDependencies").is_none());
            }
        }
    }
    fs::write(dir.join("package-lock.json"), input.to_string()).unwrap();
    for field in ["dependencies", "devDependencies"] {
        for (dep, declared, expected) in [
            ("foo", false, json!(["foo"])),
            ("bar", false, json!(["bar"])),
            ("bar", true, json!(["bar", "bar"])),
            ("other", false, Value::Null),
        ] {
            let mut host = json!({"name":"host","version":"1.0.0",(field):{(dep):"1"}});
            if declared {
                host["bundleDependencies"] = json!(["bar"]);
            }
            fs::write(dir.join("lib/package.json"), host.to_string()).unwrap();
            let lock = Shrinkwrap::load_for_inspection(dir).unwrap();
            let tree = Arborist::new(dir)
                .load_inspection_tree(lock, Some(root.clone()))
                .unwrap();
            let owner = tree.inventory.get("lib").unwrap();
            assert_eq!(owner.package["bundleDependencies"], expected, "{field} {dep}");
            let first = tree.inventory.get("node_modules/host").unwrap();
            assert!(first.package.get("bundleDependencies").is_none());
        }
    }
}

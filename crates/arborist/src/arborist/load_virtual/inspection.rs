//! Read-only loadVirtual.#resolveLinks for ls and query.
use super::VirtualLoad;
use crate::{Arborist, Error, Node, Shrinkwrap, Tree};
use indexmap::IndexMap;
use modpkg_package_json::PackageJson;
use serde_json::Value;
use std::collections::HashSet;

// #loadNode supplies a name for lock metadata. #resolveLinks later
// assigns a normalized manifest without that fallback, and the next
// alias sees this same manifest rather than a synthesized alias name.
fn refreshed_node(
    location: &str,
    package: Value,
    target: Option<String>,
    legacy: bool,
) -> Result<Node, Error> {
    use crate::node::ManifestName;

    let name = match package.get("name") {
        None => ManifestName::Absent,
        Some(Value::Null) => ManifestName::Null,
        Some(_) => ManifestName::Declared,
    };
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
    match name {
        ManifestName::Absent => {
            node.package.as_object_mut().unwrap().shift_remove("name");
        }
        ManifestName::Null => node.package["name"] = Value::Null,
        ManifestName::Declared => {}
    }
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
        let folder = manifest
            .as_ref()
            .or_else(|| lock.packages.get(""))
            .filter(|pkg| !crate::node::truthy(&pkg["name"]))
            .and_then(|_| super::virtual_root_folder(&self.path));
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
            return self.read_virtual_nodes(lock, None, mode, folder);
        };
        // A newly added workspace has no link or package in the lock
        // yet. Its missing root request still makes the flags suspect.
        let members = if pkg.get("workspaces").is_some() {
            modpkg_map_workspaces::map_workspaces(pkg, &self.path, &[])
                .map_err(|e| Error::new(e.code, e.message))?
        } else {
            Default::default()
        };
        let no_members = mode == VirtualLoad::Inspection
            && members.is_empty()
            && pkg.get("workspaces").is_some();
        let mut tree = self.read_virtual_nodes(lock, manifest, mode, folder)?;
        // An empty filesystem match is also a live selection. Drop stale
        // workspace requests before considering direct file declarations.
        // A lock-only input without a manifest returned above.
        if no_members {
            tree.set_workspaces(Default::default(), &self.path)?;
        }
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
        if updates.is_empty() && members.is_empty() {
            return Ok(tree);
        }
        // #resolveLinks constructs each link before refreshing its
        // physical target. Later aliases of the same target therefore
        // inherit the refreshed package, including indexed fields. Read
        // the manifest once and reindex only those subsequent aliases.
        let mut seen = HashSet::new();
        let mut aliases = Vec::new();
        for link in tree.inventory.nodes.values_mut() {
            if let Some(target) = link.target.as_ref().and_then(|loc| updates.get(loc)) {
                if seen.insert(target.location.as_str()) {
                    link.version.clone_from(&target.version);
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
        for node in updates.into_values().chain(aliases) {
            tree.inventory.add(node);
        }
        if members.is_empty() {
            tree.reload_edges()?;
        } else {
            // setWorkspaces uses the live manifest names. Replaying the
            // locked names here would hide a rename from checkRootEdges
            // and leave the old workspace link attached to the root.
            tree.set_workspaces(members, &self.path)?;
        }
        Ok(tree)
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
            if early {
                packages[child.as_str()] = json!({"version":"1.0.0"});
            }
            packages[new.as_str()] = json!({"version":"2.0.0"});
            if !early {
                packages[child.as_str()] = json!({"version":"1.0.0"});
            }
            let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":packages}));
            let tree = Arborist::new(".")
                .load_inspection_tree(lock.unwrap(), None)
                .unwrap();
            assert!(tree.inventory.get(&old).is_none());
            assert_eq!(tree.inventory.get(&child).is_none(), early);
            let edge = &tree.root().unwrap().edges_out[first];
            assert_eq!(edge.to.as_deref(), Some(new.as_str()));
            assert_eq!(tree.inventory.get(&new).unwrap().edges_in.len(), 1);
        }
    }
}

// npm/cli 7acc3775 lib/arborist/load-virtual.js #resolveLinks, lib/node.js
// package setter and lib/inventory.js add. An unnamed live manifest does
// not inherit the folder name supplied for the lockfile node.
#[test]
fn refreshed_target_and_later_alias_keep_an_absent_manifest_name() {
    use serde_json::json;
    use std::fs;

    for workspace in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("owner");
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("package.json"), r#"{"version":"2.0.0"}"#).unwrap();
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
            assert!(node.package.get("name").is_none());
            assert_eq!(node.declared_name(), None);
            assert_eq!(node.version.as_deref(), Some("2.0.0"));
        }
        assert_eq!(alias.pkgid(), "alias@2.0.0");
        let mut unnamed = tree.inventory.query("packageName", None);
        assert_eq!(unnamed.next().unwrap().location, alias.location);
        assert!(unnamed.next().is_none());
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

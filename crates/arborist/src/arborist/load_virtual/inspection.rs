//! Read-only loadVirtual.#resolveLinks for ls and query.
use crate::{Arborist, Error, Node, Shrinkwrap, Tree};
use indexmap::IndexMap;
use modpkg_package_json::PackageJson;
use serde_json::Value;
use std::collections::HashSet;

impl Arborist {
    /// Refresh linked members after creating the links. npm retains the
    /// link's package snapshot but resolves its version through the target.
    pub fn load_inspection_tree(
        &self,
        lock: Shrinkwrap,
        manifest: Option<Value>,
    ) -> Result<Tree, Error> {
        // Only the live project can authorize these reads. Never join a
        // lock location or resolved value to the project path.
        let lock = std::sync::Arc::new(lock);
        let Some(pkg) = manifest.as_ref() else {
            return self.read_virtual_nodes(lock, None, true);
        };
        let members = if pkg.get("workspaces").is_some() {
            modpkg_map_workspaces::map_workspaces(pkg, &self.path, &[])
                .map_err(|e| Error::new(e.code, e.message))?
        } else {
            Default::default()
        };
        let mut tree = self.read_virtual_nodes(lock, manifest, true)?;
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
                let node = Node::for_install(&loc, pkg.content, self.legacy_peer_deps)?;
                updates.insert(loc, node);
            }
        }
        // Direct file: links can change independently of the lock too.
        // Require the exact target declared by the project, and use the
        // same project-local directory checks as an ordinary file install.
        if let Some(root) = tree.root() {
            use crate::arborist::local::directory_request;
            // A direct peer can name a file: target too. Workspace paths
            // use the separately validated map above. Ignored legacy
            // peers never create an edge and cannot authorize a read.
            for edge in root.edges_out.values() {
                if edge.workspace() || edge.spec != edge.raw_spec {
                    continue;
                }
                let Some(loc) = directory_request("", &edge.raw_spec) else {
                    continue;
                };
                let target = edge
                    .to
                    .as_deref()
                    .and_then(|path| tree.inventory.get(path))
                    .and_then(|node| node.target.as_ref());
                if target != Some(&loc) || updates.contains_key(&loc) {
                    continue;
                }
                let Ok((_, path)) = self.local_path(&edge.raw_spec) else {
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
                let node = Node::for_install(&loc, pkg.content, self.legacy_peer_deps)?;
                updates.insert(loc, node);
            }
        }
        if updates.is_empty() {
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
                    aliases.push(Node::with_target_mode(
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
        tree.reload_edges()?;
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
        (Some(json!({"dependencies":{"owner":"file:different"}})), false),
        (Some(project.clone()), true),
        (Some(json!({"peerDependencies":{"owner":"file:owner"}})), true),
        (
            Some(json!({
                "peerDependencies":{"owner":"file:owner"},
                "peerDependenciesMeta":{"owner":{"optional":true}}
            })),
            true,
        ),
        (Some(json!({"peerDependencies":{"owner":"file:other"}})), false),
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
        assert_eq!(later.version, initial.version);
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
    for name in [json!(""), json!(false), json!(0), Value::Null, json!("real")] {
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

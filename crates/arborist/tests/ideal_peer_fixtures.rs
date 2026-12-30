//! npm/cli workspaces/arborist testing-peer-deps and testing-peer-deps-nested.
//! The recorded v2 pins are reproduced in memory and served without a registry.
use modpkg_arborist::{Arborist, Edge, Error, Tree};
use serde_json::{json, Value};
use std::fs;

const P: &str = "@isaacs/testing-peer-deps";
const A: &str = "@isaacs/testing-peer-deps-a";
const B: &str = "@isaacs/testing-peer-deps-b";
const C: &str = "@isaacs/testing-peer-deps-c";
const D: &str = "@isaacs/testing-peer-deps-d";

fn package(name: &str, spec: &str) -> Value {
    let (version, extra) = match (name, spec) {
        (P, "2") => ("2.0.0", json!({"dependencies":{(A):"1",(D):"2"}})),
        (P, "2 || 3") => ("3.0.0", json!({"dependencies":{(B):"2",(D):"2"}})),
        (A, "1") => ("1.2.4", json!({"peerDependencies":{(B):"1"}})),
        (A, "2") => ("2.0.0", json!({"peerDependencies":{(B):"2"}})),
        (B, "1") => ("1.2.4", json!({"peerDependencies":{(C):"1"}})),
        (B, "2") => ("2.0.1", json!({"peerDependencies":{(C):"2"}})),
        (C, "1") => ("1.2.3", json!({})),
        (C, "2") => ("2.0.0", json!({})),
        (D, "2") => ("2.0.0", json!({"dependencies":{(A):"2"}})),
        _ => panic!("unexpected spec {name}@{spec}"),
    };
    let mut pkg = json!({"name":name,"version":version,"resolved":format!("https://registry.npmjs.org/{name}/-/fixture-{version}.tgz"),"integrity":"sha512-fixture"});
    pkg.as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    pkg
}

fn fetch(edge: &Edge) -> Result<Value, Error> {
    Ok(package(&edge.name, &edge.spec))
}
fn direct(arb: &Arborist) -> Tree {
    let root = json!({"name":P,"version":"2.0.0","dependencies":{(B):"1",(D):"2"}});
    fs::write(arb.path.join("package.json"), root.to_string()).unwrap();
    arb.build_ideal_tree_at(root, None, &[], fetch).unwrap()
}

fn nested(arb: &Arborist, update: bool) -> Tree {
    let root = json!({"name":"testing-peer-deps-nested","version":"1.0.0","license":"ISC","dependencies":{(P):"2 || 3"}});
    fs::write(arb.path.join("package.json"), root.to_string()).unwrap();
    let mut lock = json!({"lockfileVersion":2,"requires":true,"packages":{"":root}});
    for (name, spec) in [(P, "2"), (A, "1"), (B, "1"), (C, "1"), (D, "2")] {
        lock["packages"][format!("node_modules/{name}")] = package(name, spec);
    }
    for name in [A, B, C] {
        lock["packages"][format!("node_modules/{D}/node_modules/{name}")] = package(name, "2");
    }
    fs::write(arb.path.join("package-lock.json"), lock.to_string()).unwrap();
    let prior = arb.load_virtual_for_install().unwrap();
    let requests = if update { vec![P.into()] } else { vec![] };
    arb.build_ideal_tree_at(root, Some(&prior), &requests, fetch)
        .unwrap()
}

fn check(tree: &Tree, is_nested: bool, update: bool) {
    let mut expect = std::collections::BTreeMap::new();
    if is_nested {
        expect.insert(
            format!("node_modules/{P}"),
            if update { "3.0.0" } else { "2.0.0" },
        );
        if !update {
            expect.insert(format!("node_modules/{A}"), "1.2.4");
        }
    }
    for (name, spec) in [
        (B, if update { "2.0.1" } else { "1.2.4" }),
        (C, if update { "2.0.0" } else { "1.2.3" }),
        (D, "2.0.0"),
    ] {
        expect.insert(format!("node_modules/{name}"), spec);
    }
    for (name, spec) in [(A, "2.0.0"), (B, "2.0.1"), (C, "2.0.0")] {
        if !update || name == A {
            expect.insert(format!("node_modules/{D}/node_modules/{name}"), spec);
        }
    }
    let actual = tree
        .inventory
        .iter()
        .filter(|(loc, _)| !loc.is_empty())
        .map(|(loc, node)| (loc.to_string(), node.version.as_deref().unwrap()))
        .collect::<std::collections::BTreeMap<_, _>>();
    assert_eq!(actual, expect);
    for (_, node) in tree.inventory.iter() {
        for edge in node.edges_out.values() {
            assert!(tree.edge_valid(edge), "{edge:?}");
        }
    }
}

fn install(arb: &Arborist, tree: Tree, is_nested: bool, update: bool) {
    let installed = arb
        .reify_tree(tree, Default::default(), |node, path| {
            fs::write(path.join("package.json"), node.package.to_string()).unwrap();
            Ok(())
        })
        .unwrap();
    check(&installed, is_nested, update);
    for (loc, node) in installed.inventory.iter() {
        let actual: Value =
            serde_json::from_slice(&fs::read(arb.path.join(loc).join("package.json")).unwrap())
                .unwrap();
        assert_eq!(actual["version"], node.package["version"]);
    }
}

#[test]
fn direct_peers_and_ideal_reuse() {
    let tmp = tempfile::tempdir().unwrap();
    let arb = Arborist::new(tmp.path());
    let tree = direct(&arb);
    check(&tree, false, false);
    let again = arb
        .build_ideal_tree_at(
            tree.root().unwrap().package.clone(),
            Some(&tree),
            &[],
            |e| panic!("unexpected fetch {e:?}"),
        )
        .unwrap();
    assert_eq!(tree.lockfile_v3().unwrap(), again.lockfile_v3().unwrap());
}

#[test]
fn nested_peers_and_update() {
    let tmp = tempfile::tempdir().unwrap();
    let arb = Arborist::new(tmp.path());
    for update in [false, true] {
        check(&nested(&arb, update), true, update);
    }
}

#[test]
fn reify_direct_peers() {
    let tmp = tempfile::tempdir().unwrap();
    let arb = Arborist::new(tmp.path());
    install(&arb, direct(&arb), false, false);
}

#[test]
fn reify_nested_peers() {
    let tmp = tempfile::tempdir().unwrap();
    let arb = Arborist::new(tmp.path());
    install(&arb, nested(&arb, false), true, false);
}

#[test]
fn reify_nested_peers_update() {
    let tmp = tempfile::tempdir().unwrap();
    let arb = Arborist::new(tmp.path());
    let tree = nested(&arb, true);
    let lock = fs::read(arb.path.join("package-lock.json")).unwrap();
    install(&arb, tree, true, true);
    assert_eq!(lock, fs::read(arb.path.join("package-lock.json")).unwrap());
}

#[test]
fn unresolvable_peer_deps() {
    let tmp = tempfile::tempdir().unwrap();
    let arb = Arborist::new(tmp.path()).with_strict_peer_deps(true);
    let pkg =
        json!({"name":"unacceptable-condition","version":"1.2.3","dependencies":{(C):"1",(B):"2"}});
    let error = arb.build_ideal_tree_at(pkg, None, &[], fetch).unwrap_err();
    assert_eq!(error.code, "ERESOLVE");
}

// npm/cli reify.js:268, including node spans from the finished timers snapshot.
// Use independent planning and installation instances on the same project.
// The public lock records the full graph before peer omission.
#[test]
fn omit_peer_keeps_lock_and_installs_non_peer_nodes() {
    use modpkg_arborist::timing::{listen_events, Event};
    use modpkg_arborist::{Flags, ReifyOptions};
    let tmp = tempfile::tempdir().unwrap();
    let root = json!({"name":P,"version":"2.0.0","dependencies":{(B):"1",(D):"2"}});
    fs::write(tmp.path().join("package.json"), root.to_string()).unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    let guard = listen_events(move |name, event| {
        tx.send((name.to_owned(), event)).unwrap();
    });
    let planner = Arborist::new(tmp.path());
    let tree = planner.build_ideal_tree_from_disk(&[], fetch).unwrap();
    let arb = Arborist::new(tmp.path());
    let mut save = modpkg_arborist::timing::Batch::save();
    let lock = {
        let _serialize = save.interval();
        tree.lockfile_v3().unwrap().to_string()
    };
    let options = ReifyOptions {
        omit: Flags {
            peer: true,
            ..Default::default()
        },
        ..Default::default()
    };
    let (installed, unchanged) = arb
        .reify_incremental(tree, options, |node, path| {
            fs::write(path.join("package.json"), node.package.to_string()).unwrap();
            Ok(())
        })
        .unwrap();
    assert!(!unchanged);
    let path = arb.path.join("package-lock.json");
    {
        let _write = save.interval();
        fs::write(&path, lock).unwrap();
    }
    drop(save);
    let lock: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    let mut omitted = 0;
    for (loc, meta) in lock["packages"].as_object().unwrap() {
        let peer = meta["peer"] == true;
        omitted += usize::from(peer);
        assert_eq!(arb.path.join(loc).is_dir(), !peer, "{loc}");
        assert_eq!(installed.inventory.get(loc).is_none(), peer, "{loc}");
    }
    assert_eq!(omitted, 3);
    let flags = installed.calc_dep_flags(Flags::default());
    assert!(flags.values().all(|flag| !flag.peer));

    drop(guard);
    let mut running = std::collections::HashSet::new();
    let mut events = Vec::new();
    for (name, event) in rx.try_iter() {
        match event {
            Event::Start => assert!(running.insert(name.clone()), "duplicate start: {name}"),
            Event::End(_) => {
                assert!(running.remove(&name), "unstarted timer: {name}");
                events.push(name);
            }
        }
    }
    assert!(running.is_empty(), "unfinished timers: {running:?}");
    events.sort();
    assert_eq!(
        events,
        [
            "arborist:ctor",
            "arborist:ctor",
            "build",
            "build:deps",
            "build:queue",
            "idealTree",
            "idealTree:#root",
            "idealTree:buildDeps",
            "idealTree:fixDepFlags",
            "idealTree:init",
            "idealTree:node_modules/@isaacs/testing-peer-deps-b",
            "idealTree:node_modules/@isaacs/testing-peer-deps-c",
            "idealTree:node_modules/@isaacs/testing-peer-deps-d",
            "idealTree:node_modules/@isaacs/testing-peer-deps-d/node_modules/@isaacs/testing-peer-deps-a",
            "idealTree:node_modules/@isaacs/testing-peer-deps-d/node_modules/@isaacs/testing-peer-deps-b",
            "idealTree:node_modules/@isaacs/testing-peer-deps-d/node_modules/@isaacs/testing-peer-deps-c",
            "idealTree:userRequests",
            "reify",
            "reify:build",
            "reify:createSparse",
            "reify:diffTrees",
            "reify:loadBundles",
            "reify:loadTrees",
            "reify:retireShallow",
            "reify:save",
            "reify:trash",
            "reify:unpack",
            "reify:unretire",
            "reifyNode:node_modules/@isaacs/testing-peer-deps-b",
            "reifyNode:node_modules/@isaacs/testing-peer-deps-d",
            "reifyNode:node_modules/@isaacs/testing-peer-deps-d/node_modules/@isaacs/testing-peer-deps-a",
        ]
    );
}

#[test]
fn direct_link_retains_optional_descendants() {
    let dir = tempfile::tempdir().unwrap();
    let arb = Arborist::new(dir.path());
    let root = json!({"name":"link-dep-has-dep-with-optional-dep","version":"1.0.0","dependencies":{"a":"./a"}});
    fs::create_dir(arb.path.join("a")).unwrap();
    fs::write(
        arb.path.join("a/package.json"),
        json!({"name":"a","version":"1.0.0","dependencies":{"rimraf":"2.2.4"}}).to_string(),
    )
    .unwrap();
    let tree=arb.build_ideal_tree_at(root,None,&[],|edge|Ok(match edge.name.as_str(){
        "rimraf"=>json!({"name":"rimraf","version":"2.2.4","optionalDependencies":{"graceful-fs":"~2"}}),
        "graceful-fs"=>json!({"name":"graceful-fs","version":"2.0.3"}),
        _=>panic!("unexpected request {edge:?}"),
    })).unwrap();
    let flags = tree.calc_dep_flags(Default::default());
    assert!(!flags["node_modules/rimraf"].optional);
    assert!(flags["node_modules/graceful-fs"].optional);
    assert!(flags.values().all(|f| !f.extraneous));
    assert_eq!(
        tree.inventory
            .get("node_modules/a")
            .unwrap()
            .target
            .as_deref(),
        Some("a")
    );
}

#[test]
fn update_preserves_directly_required_older_peer_group() {
    let tmp = tempfile::tempdir().unwrap();
    let arb = Arborist::new(tmp.path());
    let prior = nested(&arb, false);
    let mut root = prior.root().unwrap().package.clone();
    root["dependencies"][B] = "1".into();
    let tree = arb
        .build_ideal_tree_at(root, Some(&prior), &[P.into()], fetch)
        .unwrap();
    let packages = &tree.lockfile_v3().unwrap()["packages"];
    assert_eq!(packages[format!("node_modules/{B}")]["version"], "1.2.4");
    assert_eq!(packages[format!("node_modules/{C}")]["version"], "1.2.3");
    for name in [P, D] {
        assert_eq!(
            packages[format!("node_modules/{name}/node_modules/{B}")]["version"],
            "2.0.1"
        );
        assert_eq!(
            packages[format!("node_modules/{name}/node_modules/{C}")]["version"],
            "2.0.0"
        );
    }
}

#[test]
fn symlinked_project_reuses_ideal_tree() {
    let tmp = tempfile::tempdir().unwrap();
    let real = tmp.path().join("testing-peer-deps");
    let path = tmp.path().join("testing-peer-deps-link");
    let pkg = json!({"name":P,"version":"2.0.0","dependencies":{(B):"1",(D):"2"}});
    fs::create_dir(&real).unwrap();
    fs::write(real.join("package.json"), pkg.to_string()).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink("testing-peer-deps", &path).unwrap();
    #[cfg(windows)]
    std::os::windows::fs::symlink_dir(&real, &path).unwrap();

    let mut slot = None;
    let first = Arborist::new(&path)
        .build_ideal_tree_cached(&mut slot, fetch)
        .unwrap();
    check(first.tree(), false, false);
    let link = first.root_link().unwrap();
    // npm/cli 7acc3775 lib/link.js _loadDeps, even for the project link.
    assert_eq!(link.edges_out.capacity(), 0);
    assert!(!first.tree().root().unwrap().edges_out.is_empty());
    assert_eq!(link.target.as_deref(), Some(""));
    assert_eq!(link.location, "../testing-peer-deps-link");
    assert_eq!(link.name, "testing-peer-deps-link");
    assert_eq!(link.package_name(), P);
    assert_eq!(link.version.as_deref(), Some("2.0.0"));
    assert_eq!(link.package["resolved"], "file:testing-peer-deps");
    assert_eq!(first.realpath(), real.canonicalize().unwrap());
    assert_eq!(first.path().file_name().unwrap(), "testing-peer-deps-link");
    let original = std::ptr::from_ref(first.tree());

    let second = Arborist::new(&path)
        .build_ideal_tree_cached(&mut slot, |e| panic!("unexpected fetch {e:?}"))
        .unwrap();
    assert!(std::ptr::eq(original, second.tree()));
    check(second.tree(), false, false);

    // Selecting the physical path must not retain the previous link wrapper.
    let physical = Arborist::new(real)
        .build_ideal_tree_cached(&mut slot, fetch)
        .unwrap();
    assert!(physical.root_link().is_none());
    check(physical.tree(), false, false);
}

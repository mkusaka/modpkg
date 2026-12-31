//! Rust ports of npm/cli workspaces/arborist/test/node.js.
use modpkg_arborist::{Arborist, Node, Shrinkwrap, Tree};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

fn graph(packages: Value) -> Tree {
    let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":packages})).unwrap();
    Arborist::load_from_shrinkwrap(lock, None).unwrap()
}

#[test]
fn package_name_and_folder_name() {
    let node = Node::new("path/to/bar", json!({"name":"foo"})).unwrap();
    assert_eq!(node.name, "bar");
    assert_eq!(node.package_name(), "foo");
}

#[test]
fn version_reads_live_package() {
    let mut node = Node::new("some/path", json!({})).unwrap();
    assert_eq!(node.version(), "");
    node.package["version"] = "1.2.3".into();
    assert_eq!(node.version(), "1.2.3");
}

#[test]
fn identity_priority() {
    let compare = |a: &Node, b: &Node, expected| {
        assert_eq!(a.matches(b), expected);
        assert_eq!(b.matches(a), expected);
    };
    let node = |loc, pkg: &Value| Node::new(loc, pkg.clone()).unwrap();
    let mut pkg = json!({"name":"x","version":"1.2.3"});
    let top = node("foo", &pkg);
    compare(&top, &top, true);
    compare(&top, &node("foo", &pkg), true);
    compare(&node("a/x", &pkg), &node("b/x", &pkg), false);
    let mut a = node("a/x", &pkg);
    let mut b = node("b/x", &pkg);
    a.target = Some("foo".into());
    b.target = a.target.clone();
    compare(&a, &b, true);
    let child = "node_modules/x";
    let nested = "node_modules/x/node_modules/x";
    let a = node(child, &pkg);
    compare(&a, &node(nested, &pkg), true);
    pkg["version"] = "1.2.3-b".into();
    compare(&a, &node(nested, &pkg), false);
    pkg["resolved"] = "https://registry.npmjs.org/x/-/x-1.2.3.tgz".into();
    let b = node(nested, &pkg);
    pkg["version"] = "1.2.3-a".into();
    compare(&node(child, &pkg), &b, true);
    pkg["integrity"] = "sha512-xyzabc".into();
    let a = node(child, &pkg);
    compare(&a, &node(nested, &pkg), true);
    compare(&a, &node("node_modules/other", &pkg), false);
    pkg["integrity"] = "sha512-foobar".into();
    compare(&a, &node(nested, &pkg), false);
}

#[test]
fn logical_identity_respects_portable_legacy_metadata() {
    let cases = [
        (
            json!({"_integrity":"sha512-YQ=="}),
            json!({"_integrity":"sha512-Yg=="}),
            false,
        ),
        (
            json!({"_integrity":"sha512-YQ==","version":"2.0.0"}),
            json!({"integrity":"sha512-YQ=="}),
            true,
        ),
        (
            json!({"integrity":"sha512-YQ==","_integrity":"sha512-Yg=="}),
            json!({"integrity":"sha512-YQ=="}),
            true,
        ),
        (
            json!({"_resolved":"https://a.example/x.tgz"}),
            json!({"_resolved":"https://b.example/x.tgz"}),
            false,
        ),
        (
            json!({"_resolved":"https://a.example/x.tgz","resolved":"https://b.example/x.tgz"}),
            json!({"_resolved":"https://b.example/x.tgz"}),
            true,
        ),
        (
            json!({"_resolved":"file:/old/x.tgz","_where":"/old"}),
            json!({"_resolved":"file:/new/x.tgz"}),
            true,
        ),
        (
            json!({"_resolved":"file:/old/x.tgz"}),
            json!({"_resolved":"file:/new/x.tgz"}),
            false,
        ),
        (
            json!({"_integrity":"","_resolved":"https://a.example/x.tgz"}),
            json!({"_integrity":"sha512-Yg==","_resolved":"https://a.example/x.tgz"}),
            true,
        ),
    ];
    let mut inputs = vec![];
    let package = |mut fields: Value| {
        fields["name"] = "x".into();
        fields
            .as_object_mut()
            .unwrap()
            .entry("version")
            .or_insert(json!("1.0.0"));
        fields
    };
    for (a, b, expected) in cases {
        let a = Node::new("node_modules/x", package(a)).unwrap();
        let b = Node::new("node_modules/y/node_modules/x", package(b)).unwrap();
        assert_eq!(
            a.matches(&b),
            expected,
            "{:?} vs {:?}",
            a.package,
            b.package
        );
        assert_eq!(b.matches(&a), expected);
        inputs.push(json!([a.package, b.package, expected]));
    }
    if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
        let output = std::process::Command::new("node")
            .arg("-e")
            .arg(r#"
                const { Node } = require('node:module').createRequire(process.argv[1])('@npmcli/arborist')
                const { resolve } = require('node:path')
                const make = (pkg, path) => new Node({
                  parent: new Node({path: resolve(path)}),
                  name: 'x', pkg, integrity: pkg.integrity, resolved: pkg.resolved,
                })
                for (const [a, b, expected] of JSON.parse(process.argv[2])) {
                  const left = make(a, 'left')
                  const right = make(b, 'right')
                  require('node:assert/strict').equal(left.matches(right), expected)
                  require('node:assert/strict').equal(right.matches(left), expected)
                }
            "#)
            .arg(oracle)
            .arg(json!(inputs).to_string())
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
    }
}

#[test]
fn ancestry_includes_filesystem_parent() {
    let mut tree = graph(json!({"":{"name":"root","version":"1.2.3"}}));
    let mut loc = String::new();
    for name in ["a", "b", "c", "d", "e", "f", "g"] {
        if !loc.is_empty() {
            loc.push('/');
        }
        if name != "d" {
            loc.push_str("node_modules/");
        }
        loc.push_str(name);
        tree.inventory
            .add(Node::new(&loc, json!({"name":name,"version":"1.2.3"})).unwrap());
    }
    assert_eq!(
        tree.ancestry(&loc)
            .map(Node::package_name)
            .collect::<Vec<_>>(),
        ["g", "f", "e", "d", "c", "b", "a", "root"]
    );
}

#[test]
fn no_incoming_edge() {
    let tree = graph(json!({"":{}}));
    assert!(!tree.is_registry_dependency(tree.root().unwrap()));
}

fn registry_edges(extra: bool) -> bool {
    let mut packages = json!({"":{"dependencies":{"registry":"","tar":""}},
      "node_modules/node":{"version":"1.0.0"},
      "node_modules/registry":{"dependencies":{"node":"^1.0.0"}}});
    if extra {
        packages["node_modules/tar"] = json!({"dependencies":{"node":"file:node"}});
    }
    let tree = graph(packages);
    tree.is_registry_dependency(tree.inventory.get("node_modules/node").unwrap())
}

#[test]
fn mixed_registry_edges() {
    assert!(!registry_edges(true));
}

#[test]
fn only_registry_edges() {
    assert!(registry_edges(false));
}

#[test]
fn declared_workspace_links_and_targets() {
    let tree = graph(json!({
        "":{"name":"workspaces_root","workspaces":["foo","bar"]},
        "foo":{"name":"foo","version":"1.2.3"},"bar":{"name":"bar","version":"1.2.3"},"unknown":{"name":"unknown","version":"1.2.3"},
        "node_modules/foo":{"resolved":"foo","link":true},
        "node_modules/bar":{"resolved":"bar","link":true},
        "node_modules/unknown":{"resolved":"unknown","link":true}
    }));
    for loc in ["foo", "bar", "node_modules/foo", "node_modules/bar"] {
        assert!(tree.is_workspace(tree.inventory.get(loc).unwrap()), "{loc}");
    }
    for loc in ["", "unknown", "node_modules/unknown"] {
        assert!(
            !tree.is_workspace(tree.inventory.get(loc).unwrap()),
            "{loc}"
        );
    }
}

fn paths(dir: &Path, name: &str) -> Vec<PathBuf> {
    if cfg!(windows) {
        vec![
            dir.join(name),
            dir.join(format!("{name}.cmd")),
            dir.join(format!("{name}.ps1")),
        ]
    } else {
        vec![dir.join(name)]
    }
}
fn commands(global: bool) {
    let tree = graph(json!({
        "":{"bin":{"c":"blorp"}},
        "node_modules/@foo/bar":{"bin":{"bar":"foo"}},
        "node_modules/foo":{"bin":{"foo":"bloo"}},
        "node_modules/foo/node_modules/bar":{"bin":{"bar":"noscope"}},
        "node_modules/nobin":{},
        "node_modules/linkfoo":{"link":true,"resolved":"d/e/f"},
        "d/e/f":{"name":"linkfoo","bin":{"d":"from-link"}}
    }));
    let project = Path::new("/usr/local/lib");
    let dir = match (global, cfg!(windows)) {
        (false, _) => project.join("node_modules/.bin"),
        (true, true) => project.into(),
        (true, false) => project.parent().unwrap().join("bin"),
    };
    let bins = |loc: &str| {
        tree.bin_paths(tree.inventory.get(loc).unwrap(), project, global)
            .unwrap()
    };
    for loc in ["", "node_modules/nobin", "d/e/f"] {
        assert!(bins(loc).is_empty());
    }
    for (loc, name) in [
        ("node_modules/linkfoo", "d"),
        ("node_modules/@foo/bar", "bar"),
        ("node_modules/foo", "foo"),
    ] {
        assert_eq!(bins(loc), paths(&dir, name));
    }
    assert_eq!(
        bins("node_modules/foo/node_modules/bar"),
        paths(&project.join("node_modules/foo/node_modules/.bin"), "bar")
    );
}

#[test]
fn local_bin_paths() {
    commands(false);
}
#[test]
fn global_bin_paths() {
    commands(true);
}

#[test]
fn normalized_bin_names_do_not_mutate_metadata() {
    let bin = json!({"../../../sentinel":"bin/traversal.js","/tmp/absolute":"bin/absolute.js","..\\..\\windows":"bin/windows.js","C:\\outside\\drive":"bin/drive.js","invalid":123});
    let mut tree = graph(json!({"":{}}));
    tree.inventory
        .add(Node::new("node_modules/evil", json!({"bin":bin})).unwrap());
    let node = tree.inventory.get("node_modules/evil").unwrap();
    let root = Path::new("/a/b/c");
    let expected: Vec<_> = ["sentinel", "absolute", "windows", "drive"]
        .into_iter()
        .flat_map(|name| paths(&root.join("node_modules/.bin"), name))
        .collect();
    assert_eq!(tree.bin_paths(node, root, false).unwrap(), expected);
    assert_eq!(node.package["bin"], bin);
}

#[test]
fn bundled_dependencies_follow_parent_and_deduped_consumers() {
    let tree = graph(json!({
        "":{"name":"root","dependencies":{"a":"","b":"","d":"","e":"","f":""},"bundleDependencies":["a"]},
        "node_modules/a":{"dependencies":{"b":"","aa":""}},
        "node_modules/a/node_modules/aa":{},
        "node_modules/b":{"dependencies":{"c":""}},
        "node_modules/c":{"dependencies":{"cc":""}},
        "node_modules/c/node_modules/cc":{"dependencies":{"d":""}},
        "node_modules/d":{},
        "node_modules/e":{},
        "node_modules/f":{"dependencies":{"fa":"","fb":""},"bundleDependencies":["fb"]},
        "node_modules/f/node_modules/fa":{},
        "node_modules/f/node_modules/fb":{"dependencies":{"e":"","fc":""}},
        "node_modules/f/node_modules/fc":{"dependencies":{"fb":""}}
    }));
    let bundled = tree.bundled_locations();
    for loc in ["a", "a/node_modules/aa", "b", "c", "c/node_modules/cc", "d"] {
        let path = format!("node_modules/{loc}");
        assert_eq!(tree.bundler(&path).unwrap().location, "");
        assert!(bundled.contains(path.as_str()));
    }
    for loc in ["e", "f", "f/node_modules/fa"] {
        let path = format!("node_modules/{loc}");
        assert!(tree.bundler(&path).is_none());
        assert!(!bundled.contains(path.as_str()));
    }
    for loc in ["fb", "fc"] {
        let path = format!("node_modules/f/node_modules/{loc}");
        assert_eq!(tree.bundler(&path).unwrap().location, "node_modules/f");
        assert!(bundled.contains(path.as_str()));
    }
}

#[test]
fn explicit_bundler_traversal_state() {
    let tree = graph(
        json!({"":{"name":"root","dependencies":{"a":"*"},"bundleDependencies":["a"]},"node_modules/a":{"version":"1.0.0"}}),
    );
    let mut visited = Vec::new();
    let loc = "node_modules/a";
    assert_eq!(tree.bundler_with_visited(loc, &mut visited), tree.root());
    assert_eq!(visited, [loc, ""]);
    assert!(tree.bundler_with_visited(loc, &mut visited).is_none());
    assert_eq!(visited, [loc, ""]);
    assert_eq!(tree.bundler(loc), tree.root());
    let mut duplicates = vec![String::new(), String::new()];
    assert_eq!(tree.bundler_with_visited(loc, &mut duplicates), tree.root());
    assert_eq!(duplicates, ["", "", loc]);
}

#[test]
fn distinguish_absent_and_empty_workspace_map() {
    let mut tree = graph(json!({"":{"name":"workspaces_root"}}));
    let base = Path::new("/home/user/projects/workspaces_root");
    assert!(tree.root().unwrap().workspaces(base).is_none());
    tree.set_workspaces(Default::default(), base).unwrap();
    assert_eq!(
        tree.root().unwrap().workspaces(base),
        Some(Default::default())
    );
}

fn member_map(base: &Path, names: &[&str]) -> modpkg_map_workspaces::Workspaces {
    names
        .iter()
        .map(|n| (n.to_string(), base.join(n)))
        .collect()
}

#[test]
fn replace_workspaces() {
    let mut tree = graph(json!({"":{"name":"workspaces_root","dependencies":{"foo":"^1.0.0"}}}));
    let base = Path::new("/home/user/projects/workspaces_root");
    tree.set_workspaces(member_map(base, &["foo", "bar"]), base)
        .unwrap();
    assert!(tree.root().unwrap().edges_out["foo"].workspace());
    tree.set_workspaces(Default::default(), base).unwrap();
    assert_eq!(
        tree.root().unwrap().workspaces(base),
        Some(Default::default())
    );
    assert_eq!(tree.root().unwrap().edges_out["foo"].spec, "^1.0.0");
    assert!(!tree.root().unwrap().edges_out.contains_key("bar"));
}

#[test]
fn replace_workspaces_keeps_existing_links() {
    let mut tree = graph(
        json!({"":{"name":"workspaces_root"},"foo":{"name":"foo"},"node_modules/foo":{"link":true,"resolved":"foo"}}),
    );
    let base = Path::new("/home/user/projects/workspaces_root");
    tree.set_workspaces(member_map(base, &["foo"]), base)
        .unwrap();
    let before = tree.root().unwrap().edges_out["foo"].clone();
    let both = member_map(base, &["foo", "bar"]);
    tree.set_workspaces(both.clone(), base).unwrap();
    assert_eq!(tree.root().unwrap().edges_out["foo"], before);
    assert_eq!(tree.root().unwrap().workspaces(base), Some(both));
    assert!(tree.is_workspace(tree.inventory.get("foo").unwrap()));
    assert_eq!(
        tree.inventory
            .get("node_modules/foo")
            .unwrap()
            .edges_in
            .len(),
        1
    );
    assert_eq!(
        tree.set_workspaces(member_map(base, &["../outside"]), base)
            .unwrap_err()
            .code,
        "EINVALIDLOCATION"
    );
    assert_eq!(tree.root().unwrap().edges_out["foo"], before);
}

#[test]
fn virtual_link_placement_compares_targets_across_inventories() {
    use modpkg_arborist::{CanPlaceDep, Placement};

    // The virtual candidate overrides the source spec. npm can keep that
    // candidate only if its linked package matches the installed one.
    let installed = graph(json!({
        "":{"name":"project","dependencies":{"x":"file:requested/x"}},
        "node_modules/x":{"link":true,"resolved":"installed/x"},
        "installed/x":{"name":"x","version":"1.0.0"}
    }));
    let root = installed.root().unwrap();
    let edge = &root.edges_out["x"];
    for (path, version, expected) in [
        ("installed/x", "1.0.0", Placement::Keep),
        ("candidate/x", "1.0.0", Placement::Keep),
        ("installed/x", "2.0.0", Placement::Replace),
        ("candidate/x", "2.0.0", Placement::Replace),
    ] {
        let group = graph(json!({
            "":{"name":"group","dependencies":{"x":format!("file:{path}")}},
            "node_modules/x":{"link":true,"resolved":path},
            (path):{"name":"x","version":version}
        }));
        let result = CanPlaceDep::default()
            .check_group(&installed, root, edge, &group, |_| false)
            .unwrap();
        assert_eq!(result.placement, expected, "{path} {version}");
    }
}

#[test]
fn workspace_edges_precede_and_shadow_manifest_spellings() {
    let mut tree = graph(json!({
        "":{"name":"project","peerDependencies":{"peer":"1"},
            "dependencies":{"first":"1","TOOL":"2","other":"3"},
            "devDependencies":{"last":"4"},"acceptDependencies":{"other":"5"}}
    }));
    let base = Path::new("project");
    let order = |tree: &Tree| {
        tree.root()
            .unwrap()
            .edges_out
            .keys()
            .cloned()
            .collect::<Vec<_>>()
    };
    let snapshot = |tree: &Tree| {
        tree.root()
            .unwrap()
            .edges_out
            .values()
            .map(|edge| {
                json!([
                    edge.name,
                    edge.kind.as_str(),
                    edge.accept(tree.root().unwrap())
                ])
            })
            .collect::<Vec<_>>()
    };
    let alternate = Node::new("node_modules/other", json!({"version":"5.0.0"})).unwrap();
    let accepts =
        |tree: &Tree| tree.satisfied_by(&tree.root().unwrap().edges_out["other"], &alternate);
    assert!(accepts(&tree));
    let original = order(&tree);
    let mut states = vec![snapshot(&tree)];
    tree.set_workspaces(member_map(base, &["tool", "member"]), base)
        .unwrap();
    assert_eq!(
        order(&tree),
        ["tool", "member", "peer", "first", "other", "last"]
    );
    states.push(snapshot(&tree));
    assert!(tree.root().unwrap().edges_out["tool"].workspace());
    tree.set_workspaces(member_map(base, &["other"]), base)
        .unwrap();
    assert_eq!(order(&tree), ["other", "peer", "first", "TOOL", "last"]);
    states.push(snapshot(&tree));
    assert_eq!(tree.root().unwrap().edges_out["TOOL"].spec, "2");
    assert!(!accepts(&tree));
    tree.set_workspaces(Default::default(), base).unwrap();
    assert_eq!(order(&tree), original);
    assert!(accepts(&tree));
    states.push(snapshot(&tree));
    if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
        let output = std::process::Command::new("node")
            .arg("-e")
            .arg(r#"
                const { Node } = require('node:module').createRequire(process.argv[1])('@npmcli/arborist')
                const { resolve } = require('node:path')
                const root = new Node({path: process.cwd(), pkg: JSON.parse(process.argv[2])})
                const snapshot = () => [...root.edgesOut.values()].map(e => [e.name, e.type, e.accept])
                const states = [snapshot()]
                for (const members of [['tool', 'member'], ['other'], []]) {
                  root.workspaces = new Map(members.map(name => [name, resolve(name)]))
                  states.push(snapshot())
                }
                console.log(JSON.stringify(states))
            "#)
            .arg(oracle)
            .arg(tree.root().unwrap().package.to_string())
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        let expected: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(json!(states), expected);
    }
}

#[test]
fn child_resolution_tracks_the_latest_spelling_without_changing_package_identity() {
    // A virtual inventory makes collisions deterministic on both
    // case-sensitive and case-insensitive filesystems.
    let mut tree = graph(json!({
        "":{"name":"project","dependencies":{"tool":"1"}},
        "node_modules/tool":{"version":"1.0.0"}
    }));
    let check = |tree: &Tree, to: Option<&str>, error: Option<&str>| {
        let edge = &tree.root().unwrap().edges_out["tool"];
        assert_eq!(edge.to.as_deref(), to);
        assert_eq!(tree.edge_error(edge), error);
        for (loc, node) in tree.inventory.iter().filter(|(loc, _)| !loc.is_empty()) {
            assert_eq!(node.edges_in.len(), usize::from(Some(loc) == to), "{loc}");
        }
    };
    check(&tree, Some("node_modules/tool"), None);
    for loc in ["node_modules/Tool", "node_modules/TOOL"] {
        tree.inventory
            .add(Node::new(loc, json!({"version":"1.0.0"})).unwrap());
        tree.reload_edges().unwrap();
        check(&tree, Some(loc), Some("INVALID"));
    }
    for (remove, next, error) in [
        (
            "node_modules/TOOL",
            Some("node_modules/Tool"),
            Some("INVALID"),
        ),
        ("node_modules/Tool", Some("node_modules/tool"), None),
        ("node_modules/tool", None, Some("MISSING")),
    ] {
        tree.inventory.delete(remove).unwrap();
        tree.reload_edges().unwrap();
        check(&tree, next, error);
    }
}

#[test]
fn nearest_case_variant_shadows_exact_ancestor_and_preserves_parent_spelling() {
    let tree = graph(json!({
        "":{"name":"project","dependencies":{"Host":"1","@SCOPE/Tool":"1"}},
        "node_modules/Host":{"version":"1.0.0","dependencies":{"@scope/tool":"1"}},
        "node_modules/Host/node_modules/@Scope/TOOL":{"version":"1.0.0"},
        "node_modules/@scope/tool":{"version":"1.0.0"}
    }));
    let outer = &tree.root().unwrap().edges_out["@SCOPE/Tool"];
    assert_eq!(outer.to.as_deref(), Some("node_modules/@scope/tool"));
    assert_eq!(tree.edge_error(outer), Some("INVALID"));
    let host = tree.inventory.get("node_modules/Host").unwrap();
    let inner = &host.edges_out["@scope/tool"];
    assert_eq!(
        inner.to.as_deref(),
        Some("node_modules/Host/node_modules/@Scope/TOOL")
    );
    assert_eq!(tree.edge_error(inner), Some("INVALID"));

    if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
        let output = std::process::Command::new("node")
            .arg("-e")
            .arg(r#"
                const { Node } = require('node:module').createRequire(process.argv[1])('@npmcli/arborist')
                const root = new Node({ path: process.cwd(), pkg: {
                  name: 'project', dependencies: { Host: '1', '@SCOPE/Tool': '1' }
                } })
                const child = (parent, name, dependencies = {}) =>
                  new Node({parent, name, pkg: {name, version: '1.0.0', dependencies}})
                const host = child(root, 'Host', { '@scope/tool': '1' })
                child(root, '@scope/tool')
                child(host, '@Scope/TOOL')
                const read = (owner, name) => {
                  const edge = owner.edgesOut.get(name)
                  return [edge.to.location, edge.error]
                }
                console.log(JSON.stringify([read(root, '@SCOPE/Tool'), read(host, '@scope/tool')]))
            "#)
            .arg(oracle)
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        let expected: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(
            expected,
            json!([
                [outer.to, tree.edge_error(outer)],
                [inner.to, tree.edge_error(inner)]
            ])
        );
    }
}

// npm/cli 7acc3775 lib/can-place-dep.js checkCanPlaceCurrent and
// test/node.js matches: only a candidate link requires a linked peer.
#[test]
fn ordinary_candidate_matches_an_installed_link_by_its_own_resolution() {
    use modpkg_arborist::{CanPlaceDep, Placement};

    let installed = graph(json!({
        "":{"name":"project","dependencies":{"x":"1"}},
        "node_modules/x":{"link":true,"resolved":"installed/x"},
        "installed/x":{"name":"x","version":"1.0.0"}
    }));
    let root = installed.root().unwrap();
    let edge = &root.edges_out["x"];
    for source in [
        None,
        Some("file:../installed/x"),
        Some("https://example.test/x.tgz"),
    ] {
        let mut pkg = json!({"version":"1.0.0"});
        if let Some(url) = source {
            pkg["resolved"] = json!(url);
        }
        let group = graph(json!({"":{"name":"group"},"node_modules/x":pkg}));
        let dep = group.inventory.get("node_modules/x").unwrap();
        for explicit_request in [false, true] {
            let policy = CanPlaceDep {
                explicit_request,
                ..Default::default()
            };
            let expected = if explicit_request || source == Some("https://example.test/x.tgz") {
                Placement::Replace
            } else {
                Placement::Keep
            };
            assert_eq!(policy.check(&installed, root, edge, dep), expected);
            let report = policy
                .check_group(&installed, root, edge, &group, |_| false)
                .unwrap();
            assert_eq!(report.placement, expected);
        }
    }
}

// npm/cli 7acc3775 test/node.js "node with only registry edges in a
// registry dep" and "node with non registry edge in is not a registry
// dep". Classification uses the standalone spec even on invalid edges.
#[test]
fn registry_dependency_parses_each_spec_without_an_extra_package_name() {
    for (spec, expected) in [
        ("@org/dep@1", true),
        ("@org/dep", true),
        ("dep@1", true),
        ("dep@latest", true),
        ("npm:other@1", true),
        ("1", true),
        ("file:foo", false),
        ("github:user/pkg", false),
    ] {
        let tree = graph(json!({
            "":{"name":"root","dependencies":{"a":spec}},
            "node_modules/a":{"version":"1.0.0"}
        }));
        let node = tree.inventory.get("node_modules/a").unwrap();
        assert_eq!(tree.is_registry_dependency(node), expected, "{spec}");
    }
}

// npm/cli 7acc3775 node.js binPaths and load-virtual.js #resolveLinks.
// In npm 11.21.3 Link.version follows the physical target, but binPaths
// uses each Link's own package as it stood when the link was created.
#[test]
fn inspected_bin_paths_follow_each_links_manifest_snapshot() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let project = json!({"name":"root","dependencies":{"a":"file:lib","b":"file:lib"}});
    let bins = root.join("node_modules/.bin");
    std::fs::create_dir(root.join("lib")).unwrap();
    for (old, new) in [(false, false), (false, true), (true, false), (true, true)] {
        let mut locked = json!({"name":"lib","version":"1.0.0"});
        let mut live = json!({"name":"lib","version":"2.0.0"});
        if old {
            locked["bin"] = json!({"before":"old.js"});
        }
        if new {
            live["bin"] = json!({"after":"new.js"});
        }
        std::fs::write(root.join("lib/package.json"), live.to_string()).unwrap();
        let lock = Shrinkwrap::from_json(json!({
            "lockfileVersion":3,"packages":{
                "":project,"lib":locked,
                "node_modules/a":{"link":true,"resolved":"lib"},
                "node_modules/b":{"link":true,"resolved":"lib"}
            }
        }))
        .unwrap();
        let tree = Arborist::new(root)
            .load_inspection_tree(lock, Some(project.clone()))
            .unwrap();
        for (slot, present, command) in [
            ("node_modules/a", old, "before"),
            ("node_modules/b", new, "after"),
        ] {
            let node = tree.inventory.get(slot).unwrap();
            assert_eq!(node.version(), "2.0.0");
            let link = tree.link(slot).unwrap();
            assert_eq!(link.version(), "2.0.0");
            assert_eq!(link.package(), &node.package);
            assert_eq!(link.target().package["version"], "2.0.0");
            let snapshot = if slot == "node_modules/a" {
                "1.0.0"
            } else {
                "2.0.0"
            };
            assert_eq!(link.package()["version"], snapshot);
            let incoming = tree.links_in("lib");
            let reverse = incoming.iter().find(|l| l.node().location == slot).unwrap();
            assert_eq!(reverse.package(), link.package());
            let actual = tree.bin_paths(node, root, false).unwrap();
            if present {
                assert_eq!(actual, paths(&bins, command));
            } else {
                assert!(actual.is_empty());
            }
        }
    }
}

// npm/cli 7acc3775 test/node.js "replace workspaces" and lib/node.js
// set workspaces. An explicit map replaces even a literal "." selection.
#[test]
fn resolved_workspace_replacements_do_not_replay_the_root_glob() {
    let base = Path::new("/home/user/projects/root");
    for glob in [".", "packages/*"] {
        let mut tree = graph(json!({
            "":{"name":"r","workspaces":[glob],"dependencies":{"foo":"1"}}
        }));
        for name in ["r", "alias", "foo"] {
            let mut members = modpkg_map_workspaces::Workspaces::new();
            members.insert(name.to_owned(), base.to_owned());
            tree.set_workspaces(members.clone(), base).unwrap();
            let root = tree.root().unwrap();
            assert_eq!(root.workspaces(base), Some(members));
            assert!(root.edges_out[name].workspace());
            assert_eq!(root.edges_out["foo"].workspace(), name == "foo");
        }
        tree.set_workspaces(Default::default(), base).unwrap();
        let root = tree.root().unwrap();
        assert_eq!(root.workspaces(base), Some(Default::default()));
        assert_eq!(root.edges_out.len(), 1);
        assert_eq!(root.edges_out["foo"].spec, "1");
        assert_eq!(root.package["workspaces"], json!([glob]));
    }
}

// npm/cli 7acc3775 test/node.js "get workspaces", lib/arborist/index.js
// workspaceNodes and lib/node.js set workspaces. Map and edgesOut use
// different key semantics.
#[test]
fn workspace_filters_keep_both_spellings_of_a_shared_edge() {
    let mut tree = graph(json!({
        "":{"name":"r","dependencies":{"foo":"1"}},
        "packages/a":{"name":"foo"},
        "packages/b":{"name":"FOO"}
    }));
    let base = Path::new("/project");
    for names in [["foo", "FOO"], ["FOO", "foo"]] {
        let mut members = modpkg_map_workspaces::Workspaces::new();
        for name in names {
            let folder = if name == "foo" { "a" } else { "b" };
            members.insert(name.to_owned(), base.join("packages").join(folder));
        }
        tree.set_workspaces(members.clone(), base).unwrap();
        let root = tree.root().unwrap();
        assert_eq!(root.workspaces(base), Some(members));
        assert_eq!(root.edges_out.len(), 1);
        assert!(root.edges_out[names[1]].workspace());
        let filters = ["foo", "FOO", "foo"];
        let selected = tree.workspace_nodes(root, &filters, |_, msg| panic!("{msg}"));
        let locations: Vec<_> = selected.iter().map(|n| n.location.as_str()).collect();
        assert_eq!(locations, ["packages/a", "packages/b", "packages/a"]);
    }
    tree.set_workspaces(Default::default(), base).unwrap();
    assert_eq!(tree.root().unwrap().edges_out["foo"].spec, "1");
}

// npm/cli 7acc3775 test/node.js "set workspaces" and lib/edge.js
// workspace constructor validation. The final component determines type.
#[test]
fn workspace_map_rejects_archive_specs_without_replacing_existing_members() {
    let mut tree = graph(json!({"":{"name":"r"}}));
    let base = Path::new("/project");
    let original = member_map(base, &["member"]);
    tree.set_workspaces(original.clone(), base).unwrap();
    for path in ["a.tgz", "a.tar.gz", "a.tar", "a.TGZ"] {
        let mut members = original.clone();
        members.insert("other".to_owned(), base.join(path));
        let error = tree.set_workspaces(members, base).unwrap_err();
        assert_eq!(error.code, "EINVALIDEDGE");
        let root = tree.root().unwrap();
        assert_eq!(root.workspaces(base).as_ref(), Some(&original));
        assert!(!root.edges_out.contains_key("other"));
    }
    for path in ["a.tgz/child", "a.tgz.org", "a", "a.tar.zst", "a.tzst"] {
        let mut members = original.clone();
        members.insert("other".to_owned(), base.join(path));
        tree.set_workspaces(members, base).unwrap();
        assert!(tree.root().unwrap().edges_out["other"].workspace());
    }
}

// npm/cli@7acc3775 lib/node.js set workspaces runs _loadDeps again,
// including indexed declarations temporarily masked by workspace names.
#[test]
fn reassigning_workspaces_replays_displayed_string_requests() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let pkg = json!({"name":"root","dependencies":"12","optionalDependencies":{"lib":"1"}});
    std::fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    let mut tree = Arborist::new(root).load_actual_force().unwrap();
    let base = root.join("packages");
    for (names, order) in [
        (&["lib"][..], ["lib", "0", "1"]),
        (&["0"][..], ["0", "1", "lib"]),
        (&[][..], ["0", "1", "lib"]),
    ] {
        let members = member_map(&base, names);
        tree.set_workspaces(members, root).unwrap();
        let node = tree.root().unwrap();
        assert_eq!(node.package["dependencies"], "12");
        assert!(node.edges_out.keys().eq(order));
        for key in ["lib", "0", "1"] {
            assert_eq!(node.edges_out[key].workspace(), names.contains(&key));
        }
    }
    assert_eq!(tree.root().unwrap().edges_out["0"].spec, "1");
}

// npm/cli 7acc3775 test/node.js "node with non registry edge in is
// not a registry dep" plus getBundler. The same location can be reused
// for a new package that no longer requests the shared dependency.
#[test]
fn replacing_a_consumer_drops_its_registry_and_bundle_votes() {
    let tar = "node_modules/tar";
    let registry = "node_modules/registry";
    let slot = "node_modules/node";
    let mut tree = graph(json!({
        "":{"dependencies":{"tar":"","registry":""},"bundleDependencies":["tar"]},
        (tar):{"version":"1.0.0","dependencies":{"node":"file:node"}},
        (registry):{"version":"1.0.0","dependencies":{"node":"^1.0.0"}},
        (slot):{"version":"1.0.0"}
    }));
    assert!(!tree.is_registry_dependency(tree.inventory.get(slot).unwrap()));
    assert_eq!(tree.bundler(slot).unwrap().location, "");
    let replacement = Node::new(tar, json!({"version":"2.0.0"})).unwrap();
    tree.inventory.add(replacement);
    assert!(tree.is_registry_dependency(tree.inventory.get(slot).unwrap()));
    assert!(tree.bundler(slot).is_none());
    tree.inventory.delete(registry).unwrap();
    assert!(!tree.is_registry_dependency(tree.inventory.get(slot).unwrap()));
}

// npm/cli 7acc3775 lib/node.js getBundler, with an array supplied to
// the outer call. A visited consumer cannot confer its bundler twice.
#[test]
fn hoisted_bundle_walk_reuses_the_callers_visited_consumers() {
    let owner = "node_modules/owner";
    let child = "node_modules/child";
    let tree = graph(json!({
        "":{"dependencies":{"owner":"1"},"bundleDependencies":["owner"]},
        (owner):{"version":"1.0.0","dependencies":{"child":"1"}},
        (child):{"version":"1.0.0","dependencies":{"owner":"1"}}
    }));
    assert_eq!(tree.bundler(child), tree.root());
    let mut seen = vec!["removed".to_owned(), owner.to_owned()];
    assert!(tree.bundler_with_visited(child, &mut seen).is_none());
    assert_eq!(seen, ["removed", owner, child, ""]);
    let mut seen = Vec::new();
    assert_eq!(tree.bundler_with_visited(child, &mut seen), tree.root());
    assert_eq!(seen, [child, "", owner]);
}

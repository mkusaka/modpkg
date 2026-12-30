//! npm/cli workspaces/arborist/test/tree-check.js and related Node cases.
//! Unit tests need private access to recreate deliberately broken indexes.
use super::*;
use crate::{case_insensitive_map::Key, Arborist, Shrinkwrap};

fn graph(packages: Value) -> Tree {
    let data = json!({"lockfileVersion":3,"packages":packages});
    let lock = Shrinkwrap::from_json(data).unwrap();
    Arborist::load_from_shrinkwrap(lock, None).unwrap()
}

fn basic() -> Tree {
    graph(json!({
        "":{},
        "node_modules/foo":{"version":"1.2.3"},
        "node_modules/glorb":{"link":true,"resolved":"glorb"},
        "glorb":{"name":"glorb","version":"1.2.3"}
    }))
}

#[test]
fn basic_tree() {
    let tree = basic();
    let path = Path::new("/some/path");
    for loc in ["", "node_modules/glorb", "glorb"] {
        let checked = tree.check_tree(path, loc, true, true).unwrap().unwrap();
        assert!(ptr::eq(checked, tree.inventory.get(loc).unwrap()));
    }
    let absent = tree.check_tree(path, "absent", true, true).unwrap();
    assert!(absent.is_none());
}

fn failure(check: &TreeCheck<'_>, start: &str, message: &str) -> Value {
    let error = check.check(start, true).unwrap_err();
    assert_eq!(error.to_string(), message);
    assert_eq!(error.metadata["name"], "Error");
    assert!(error.metadata["log"].is_array());
    error.metadata
}

#[test]
fn inconsistent_inventory() {
    let mut tree = basic();
    let base = Path::new("/some/path");
    let location = "node_modules/disowned";
    let path = base.join(location);
    let disowned = Node::new(location, json!({"version":"1.2.3"})).unwrap();
    let other = graph(json!({
        "":{"name":"disowned","version":"1.2.3"},
        "node_modules/other":{"name":"other"}
    }));
    let detached = other.root().unwrap();
    tree.inventory.nodes.insert("xyz".into(), detached.clone());
    let mut check = TreeCheck::new(&tree, base);
    let stale = check.observation_mut("xyz").unwrap();
    stale.path.clone_from(&path);
    stale.realpath.clone_from(&path);
    assert!(check.check("", false).unwrap().is_some());
    let error = failure(&check, "", "unreachable in inventory");
    assert_eq!(error["node"], json!(path));
    assert_eq!(error["location"], "");

    tree.inventory.nodes.shift_remove("xyz");
    tree.inventory.add(disowned.clone());
    let mut check = TreeCheck::new(&tree, base);
    // A different object with an identical key is not the graph's child.
    check.observation_mut(location).unwrap().node = &disowned;
    let error = failure(&check, "", "not in inventory");
    assert_eq!(error["node"], json!(path));

    check.observation_mut(location).unwrap().node = detached;
    let error = failure(&check, "", "double root");
    assert_eq!(error["realpath"], json!(path));

    let record = check.observation_mut(location).unwrap();
    record.owner = &other;
    record.node = other.inventory.get("node_modules/other").unwrap();
    record.path = path.join("node_modules/other");
    record.realpath.clone_from(&record.path);
    let error = failure(&check, "", "node from other root in tree");
    assert_eq!(error["node"], json!(path.join("node_modules/other")));
    assert_eq!(error["tree"], json!(base));

    let nested = graph(json!({"":{"name":"disowned"}}));
    let mut check = TreeCheck::new(&tree, base);
    check.observation_mut(location).unwrap().inventory = Some(&nested.inventory);
    let error = failure(&check, "", "non-root has non-zero inventory");
    assert_eq!(error["node"], json!(path));
    assert_eq!(error["inventory"], json!([[path, ""]]));
}

#[test]
fn skip_outside_debug() {
    let mut tree = basic();
    let base = Path::new("/some/path");
    let detached = Node::new("", json!({"name":"disowned"})).unwrap();
    tree.inventory.nodes.insert("xyz".into(), detached);
    assert!(tree.check_tree(base, "", true, true).is_err());
    let root = tree.check_tree(base, "", false, true).unwrap().unwrap();
    assert!(ptr::eq(root, tree.root().unwrap()));
}

#[test]
fn nested_dev_edges() {
    let mut tree = graph(json!({
        "":{},
        "node_modules/foo":{"version":"1.2.3","devDependencies":{"x":""}}
    }));
    let base = Path::new("/some/path");
    let loc = "node_modules/foo";
    let foo = tree.inventory.nodes.get_mut(loc).unwrap();
    assert!(foo.edges_out.is_empty());
    let mut temp = Node::new("", json!({"devDependencies":{"x":""}})).unwrap();
    let mut edge = temp.edges_out.shift_remove("x").unwrap();
    edge.from = loc.into();
    foo.edges_out.insert("x".into(), edge);
    let check = TreeCheck::new(&tree, base);
    let error = failure(&check, "", "dev edges on non-top node");
    assert_eq!(error["node"], json!(base.join(loc)));
    assert_eq!(error["root"], json!(base));
    assert_eq!(error["via"], json!(base));
    assert_eq!(error["viaType"], "children");
    assert_eq!(error["devEdges"], json!([["dev", "x", "", "MISSING"]]));
}

#[test]
fn mismatched_paths() {
    let tree = graph(json!({
        "":{"dependencies":{"foo":"1"}},
        "node_modules/foo":{"version":"1.2.3"},
        "node_modules/foo/node_modules/not-root":{"version":"1.2.3"}
    }));
    let base = Path::new("/path/to/root");
    let start = "node_modules/foo";
    let child = "node_modules/foo/node_modules/not-root";
    let mut check = TreeCheck::new(&tree, base);
    check.observation_mut(child).unwrap().path = base.to_owned();
    let error = failure(&check, start, "node with same path as root");
    assert_eq!(error["node"], json!(base));
    assert_eq!(error["tree"], json!(base.join(start)));
    assert_eq!(error["viaType"], "children");
    let moved = base.join("some/where/else");
    let observed = check.observation_mut(child).unwrap();
    observed.path.clone_from(&moved);
    let error = failure(&check, start, "non-link with mismatched path/realpath");
    assert_eq!(error["node"], json!(moved));
    assert_eq!(error["realpath"], json!(base.join(child)));
    assert_eq!(error["via"], json!(base.join(start)));
}

#[test]
fn two_links_share_filesystem_parent() {
    let tree = graph(json!({
        "":{},
        "node_modules/o1":{"link":true,"resolved":"m/node_modules/n/o1"},
        "node_modules/o2":{"link":true,"resolved":"m/node_modules/n/o2"},
        "m/node_modules/n/o1":{"name":"o1"},
        "m/node_modules/n/o2":{"name":"o2"},
        "m":{}
    }));
    let parent = tree.inventory.get("m").unwrap();
    for name in ["o1", "o2"] {
        let link = tree.link(&format!("node_modules/{name}")).unwrap();
        let dest = format!("m/node_modules/n/{name}");
        assert!(ptr::eq(link.target(), tree.inventory.get(&dest).unwrap()));
        assert!(ptr::eq(tree.links_in(&dest)[0].node(), link.node()));
        assert!(ptr::eq(tree.fs_parent_of(&dest).unwrap(), parent));
    }
}

fn linked_root() -> Tree {
    let mut tree = graph(json!({
        "":{"name":"lib"},
        "data/lib":{"name":"lib"},
        "data/lib/node_modules/foo":{"version":"1.2.3"},
        "node_modules/alias":{"link":true,"resolved":"data/lib"}
    }));
    let mut root = tree.root().unwrap().clone();
    root.target = Some("data/lib".into());
    tree.inventory.add(root);
    tree
}

#[test]
fn project_root_link_and_target() {
    let tree = linked_root();
    let root = tree.root().unwrap();
    let target = tree.link("").unwrap().target();
    assert!(tree.is_project_root(root));
    assert!(tree.is_project_root(target));
    assert!(!ptr::eq(root, target));
    let alias = tree.inventory.get("node_modules/alias").unwrap();
    assert!(!tree.is_project_root(alias));
    let copy = (*target).clone();
    assert!(!tree.is_project_root(&copy));
}

#[test]
fn global_top_through_root_link() {
    let tree = linked_root();
    let foo = "data/lib/node_modules/foo";
    assert!(tree.global_top(foo, true));
    assert!(!tree.global_top(foo, false));
    assert_eq!(tree.top_node(foo, true).unwrap().location, foo);
    assert_eq!(tree.top_node(foo, false).unwrap().location, "data/lib");
}

#[test]
fn system_root_has_no_filesystem_parent() {
    let tree = graph(json!({
        "":{"name":"root"},
        "node_modules/link":{"link":true,"resolved":""}
    }));
    let root = tree.link("node_modules/link").unwrap().target();
    assert!(tree.fs_parent_of(&root.location).is_none());
    let checked = tree.check_tree(Path::new("/"), "", true, true).unwrap();
    assert!(ptr::eq(checked.unwrap(), root));
}

#[test]
fn normalized_children() {
    let mut tree = graph(json!({"":{}}));
    let decomposed = "cafe\u{301}";
    let composed = "caf\u{e9}";
    for (first, second) in [("A", "a"), (decomposed, composed)] {
        for (name, version) in [(first, "1.0.0"), (second, "2.0.0")] {
            let loc = format!("node_modules/{name}");
            let pkg = json!({"name":name,"version":version});
            tree.inventory.add(Node::new(&loc, pkg).unwrap());
        }
    }
    let index = tree.child_index("");
    assert_eq!(index.entries().len(), 2);
    for (first, second) in [("A", "a"), (decomposed, composed)] {
        let winner = *index.get(Key::Text(second)).unwrap();
        assert!(ptr::eq(winner, *index.get(Key::Text(first)).unwrap()));
        // The fast lookup used by edge resolution must agree with the
        // public children map for either spelling on every platform.
        for name in [first, second] {
            assert_eq!(
                tree.resolve("", name).as_deref(),
                Some(winner.location.as_str())
            );
        }
        assert_eq!(winner.version(), "2.0.0");
        assert_eq!(winner.name, second);
        assert_eq!(winner.package_name(), second);
    }
}

#[test]
fn global_children_are_tops() {
    let tree = graph(json!({
        "":{"name":"lib"},
        "node_modules/foo":{"version":"1.2.3"},
        "node_modules/foo/node_modules/bar":{"version":"1.2.3"}
    }));
    let foo = "node_modules/foo";
    let bar = "node_modules/foo/node_modules/bar";
    let package = tree.inventory.get(foo).unwrap();
    assert!(tree.global_top(foo, true));
    assert!(!tree.global_top(bar, true));
    assert!(ptr::eq(tree.top_node(foo, true).unwrap(), package));
    assert!(ptr::eq(tree.top_node(bar, true).unwrap(), package));
    assert_eq!(tree.top_node(bar, false).unwrap().location, "");
}

#[test]
fn omit_dev_follows_the_linked_project_root_but_stops_at_global_children() {
    use crate::{Flags, ReifyOptions};

    let mut tree = linked_root();
    let target = Node::new(
        "data/lib",
        json!({
            "name":"lib","devDependencies":{"foo":"1"}
        }),
    )
    .unwrap();
    tree.inventory.add(target);
    tree.reload_edges().unwrap();
    let child = "data/lib/node_modules/foo";
    let flags = tree.calc_dep_flags(Flags::default());
    assert!(flags[child].dev && !flags[child].extraneous);
    let options = ReifyOptions {
        omit: Flags {
            dev: true,
            ..Default::default()
        },
        ..Default::default()
    };
    assert!(tree.inert(options).unwrap().contains(child));
    tree.inventory.global_root = Some(std::sync::Arc::new(PathBuf::from("prefix")));
    assert!(!tree.inert(options).unwrap().contains(child));
}

#[test]
fn linked_project_root_and_global_top_stop_peer_placement() {
    let mut tree = linked_root();
    let target = "data/lib";
    let consumer = "data/lib/node_modules/foo";
    let provider = "data/lib/node_modules/foo/node_modules/peer";
    for (location, pkg) in [
        (target, json!({"name":"lib","peerDependencies":{"foo":"1"}})),
        (
            consumer,
            json!({"version":"1.0.0","peerDependencies":{"peer":"1"}}),
        ),
        (provider, json!({"version":"1.0.0"})),
    ] {
        tree.inventory.add(Node::new(location, pkg).unwrap());
    }
    tree.reload_edges().unwrap();
    let placement = |tree: &Tree, node: &str, name: &str| {
        tree.deepest_nesting_target(node, name)
            .unwrap()
            .location
            .clone()
    };
    let error =
        |tree: &Tree| tree.edge_error(&tree.inventory.get(consumer).unwrap().edges_out["peer"]);
    assert_eq!(placement(&tree, target, "foo"), target);
    assert_eq!(placement(&tree, consumer, "peer"), target);
    assert_eq!(error(&tree), Some("PEER LOCAL"));
    tree.inventory.global_root = Some(std::sync::Arc::new(PathBuf::from("prefix")));
    assert_eq!(placement(&tree, consumer, "peer"), consumer);
    assert_eq!(error(&tree), None);
}

#[test]
fn global_bin_paths_follow_the_linked_prefix_target() {
    let mut tree = linked_root();
    let loc = "data/lib/node_modules/foo";
    tree.inventory
        .add(Node::new(loc, json!({"bin":{"foo":"foo.js"}})).unwrap());
    let node = tree.inventory.get(loc).unwrap();
    let project = Path::new("prefix");
    let global = tree.bin_paths(node, project, true).unwrap();
    let folder = if cfg!(windows) {
        "data/lib"
    } else {
        "data/bin"
    };
    assert_eq!(global[0], project.join(folder).join("foo"));
    let local = tree.bin_paths(node, project, false).unwrap();
    assert_eq!(local[0], project.join("data/lib/node_modules/.bin/foo"));
}

#[test]
fn printable_root_link_and_target_retain_project_identity() {
    let tree = linked_root();
    let root = tree.printable(Path::new("projects/app"));
    assert_eq!(root["isProjectRoot"], true);
    assert_eq!(root["path"], "projects/app");
    assert_eq!(root["realpath"], "projects/app/data/lib");
    assert_eq!(root["resolved"], "file:app/data/lib");
    assert_eq!(root["target"]["location"], "data/lib");
    assert_eq!(root["target"]["isProjectRoot"], true);
    let view = crate::printable::Printable::new(&tree, Path::new("projects/app"));
    let alias = view.render("node_modules/alias");
    assert!(alias.get("isProjectRoot").is_none());
    assert_eq!(alias["resolved"], "file:../data/lib");
    assert_eq!(alias["target"]["isProjectRoot"], true);
}

#[test]
fn workspace_identity_is_bound_to_the_declaring_tree() {
    let packages = json!({
        "":{"name":"root","workspaces":["packages/lib"]},
        "packages/lib":{"name":"lib","version":"1.0.0"},
        "node_modules/lib":{"link":true,"resolved":"packages/lib"}
    });
    let mut tree = graph(packages.clone());
    let other = graph(packages);
    for loc in ["packages/lib", "node_modules/lib"] {
        assert!(tree.is_workspace(tree.inventory.get(loc).unwrap()));
        assert!(!tree.is_workspace(other.inventory.get(loc).unwrap()));
    }
    let mut root = tree.root().unwrap().clone();
    root.target = Some("packages/lib".into());
    tree.inventory.add(root);
    let target = tree.inventory.get("packages/lib").unwrap();
    assert!(tree.is_project_root(target));
    assert!(!tree.is_workspace(target));
    assert!(tree.is_workspace(tree.inventory.get("node_modules/lib").unwrap()));
}

#[test]
fn bin_paths_require_a_physical_package_parent() {
    let mut tree = graph(json!({"":{}}));
    let path = Path::new("project");
    let location = "node_modules/container/node_modules/tool";
    let node = Node::new(location, json!({"bin":{"tool":"tool.js"}})).unwrap();
    tree.inventory.add(node);
    let bins = |tree: &Tree| {
        let node = tree.inventory.get(location).unwrap();
        tree.bin_paths(node, path, false).unwrap()
    };
    assert!(bins(&tree).is_empty());
    tree.inventory
        .add(Node::new("node_modules/container", json!({})).unwrap());
    assert_eq!(
        bins(&tree)[0],
        path.join("node_modules/container/node_modules/.bin/tool")
    );
}

// npm/cli 7acc3775 test/tree-check.js "tree with dev edges on a nested
// dep node" and test/node.js "children of the global root are considered tops".
#[test]
fn dev_edges_are_allowed_on_physical_and_global_tops() {
    let mut tree = basic();
    let base = Path::new("/some/path");
    let folder = "node_modules/foo/fixture";
    let package = json!({"name":"fixture","devDependencies":{"tool":"1"}});
    let target = Node::new(folder, package).unwrap();
    assert!(target.edges_out["tool"].dev());
    tree.inventory.add(target);
    assert!(tree.parent_of(folder).is_none());
    let parent = tree.fs_parent_of(folder).unwrap();
    assert_eq!(parent.location, "node_modules/foo");
    TreeCheck::new(&tree, base).check("", true).unwrap();

    let path = "node_modules/foo";
    let mut temp = Node::new("", json!({"devDependencies":{"x":"1"}})).unwrap();
    let mut edge = temp.edges_out.shift_remove("x").unwrap();
    edge.from = path.into();
    let foo = tree.inventory.nodes.get_mut(path).unwrap();
    foo.edges_out.insert("x".into(), edge);
    let check = TreeCheck::new(&tree, base);
    failure(&check, "", "dev edges on non-top node");
    tree.inventory.global_root = Some(std::sync::Arc::new(base.to_owned()));
    TreeCheck::new(&tree, base).check("", true).unwrap();
}

// npm/cli 7acc3775 test/tree-check.js "break some stuff": the first error
// and its viaType follow traversal order, not the order of inventory rows.
#[test]
fn diagnose_package_children_before_filesystem_children() {
    let tree = graph(json!({
        "":{},
        "packages/first":{"name":"first","version":"1.0.0"},
        "node_modules/second":{"version":"1.0.0"}
    }));
    let base = Path::new("/some/path");
    let mut check = TreeCheck::new(&tree, base);
    for key in ["packages/first", "node_modules/second"] {
        check.observation_mut(key).unwrap().realpath = base.join("wrong");
    }
    let message = "non-link with mismatched path/realpath";
    let error = failure(&check, "", message);
    assert_eq!(error["viaType"], "children");
    assert_eq!(error["node"], json!(base.join("node_modules/second")));
}

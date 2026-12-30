//! Port of the shared node construction and replacement fixture in test/node.js.
use modpkg_arborist::{Arborist, Flags, Node, Shrinkwrap, Tree};
use serde_json::json;
use std::ptr;

const PROD: &str = "node_modules/prod";
const META: &str = "node_modules/prod/node_modules/meta";
const TOP: &str = "node_modules/meta";
const FOO: &str = "node_modules/prod/foo";
const TARGET: &str = "elsewhere/prod";

fn fixture(metadata: bool) -> Tree {
    let mut tree = if metadata {
        let data = json!({"lockfileVersion":2,"packages":{},"dependencies":{}});
        let lock = Shrinkwrap::from_json(data).unwrap();
        Arborist::load_from_shrinkwrap(lock, None).unwrap()
    } else {
        Arborist::build_ideal_tree(json!({"name":"root"}), |_| unreachable!()).unwrap()
    };
    let packages = json!({
        "":{"name":"root","bundleDependencies":["bundled"],
            "dependencies":{"prod":"1.x","bundled":"","missing":""},
            "devDependencies":{"dev":"","overlap":""},
            "optionalDependencies":{"optional":"","overlap":"","optMissing":""}},
        (PROD):{"name":"prod","version":"1.2.3","dependencies":{"meta":""},
            "peerDependencies":{"peer":""},"resolved":"prod","integrity":"prod"},
        (FOO):{"name":"foo","version":"1.2.3","dependencies":{"meta":""}},
        (META):{"name":"meta","version":"1.2.3","devDependencies":{"missing":""},
            "dependencies":{"bundled":""},"_resolved":"meta","_integrity":"meta"},
        "node_modules/bundled":{"name":"bundled","version":"1.2.3","dependencies":{"meta":""},
            "resolved":"bundled","integrity":"bundled"},
        "node_modules/dev":{"version":"1.2.3","resolved":"dev","integrity":"dev"},
        "node_modules/optional":{"version":"1.2.3","resolved":"opt","integrity":"opt"},
        "node_modules/peer":{"version":"1.2.3","resolved":"peer","integrity":"peer"},
        "node_modules/extraneous":{"version":"1.2.3","resolved":"extraneous","integrity":"extraneous"}
    });
    for (loc, pkg) in packages.as_object().unwrap() {
        tree.inventory.add(Node::new(loc, pkg.clone()).unwrap());
    }
    tree.reload_edges().unwrap();
    tree
}

fn node<'a>(tree: &'a Tree, loc: &str) -> &'a Node {
    tree.inventory.get(loc).unwrap()
}

fn link(tree: &Tree, location: &str, target: &str) -> Node {
    let mut link = Node::new(location, node(tree, target).package.clone()).unwrap();
    link.target = Some(target.into());
    link.edges_out.clear();
    link
}

// Project test/node.js.test.cjs onto the shared graph fields. TAP repeats
// nodes in its inventory, children and fsChildren. Check each inventory
// record once, keeping filesystem children and links distinct.
fn snapshot(
    tree: &Tree,
    bundled_in: usize,
    metas: &[(&str, usize, &str, &str)],
    alias: Option<&str>,
) {
    let row = |location: &str, incoming: usize, outgoing: &[&str], pin: Option<&str>| {
        let current = node(tree, location);
        assert_eq!(current.location, location);
        assert!(current.errors.is_empty());
        assert!(!current.inert());
        assert_eq!(current.edges_in.len(), incoming, "{location}");
        let mut names: Vec<_> = current.edges_out.keys().map(String::as_str).collect();
        names.sort_unstable();
        assert_eq!(names, outgoing, "{location}");
        assert!(current.target.is_none());
        let pkg = &current.package;
        for (key, legacy) in [("resolved", "_resolved"), ("integrity", "_integrity")] {
            let value = pkg[key].as_str().or_else(|| pkg[legacy].as_str());
            assert_eq!(value, pin, "{location} {key}");
        }
    };
    assert_eq!(
        tree.inventory.iter().len(),
        8 + metas.len() + usize::from(alias.is_some())
    );
    row(
        "",
        0,
        &[
            "bundled",
            "dev",
            "missing",
            "optMissing",
            "optional",
            "overlap",
            "prod",
        ],
        None,
    );
    row(PROD, 1, &["meta", "peer"], Some("prod"));
    row(FOO, 0, &["meta"], None);
    row(
        "node_modules/bundled",
        bundled_in,
        &["meta"],
        Some("bundled"),
    );
    row("node_modules/dev", 1, &[], Some("dev"));
    row("node_modules/optional", 1, &[], Some("opt"));
    row("node_modules/peer", 1, &[], Some("peer"));
    row("node_modules/extraneous", 0, &[], Some("extraneous"));
    for &(path, incoming, outgoing, pin) in metas {
        row(path, incoming, &[outgoing], Some(pin));
    }
    if let Some(path) = alias {
        let link = node(tree, path);
        assert_eq!(link.name, "metameta");
        assert_eq!(link.target.as_deref(), Some(TOP));
        assert!(link.edges_in.is_empty());
        assert!(link.edges_out.is_empty());
    }
}

fn run(metadata: bool) -> Tree {
    let mut tree = fixture(metadata);
    let root = tree.root().unwrap();
    assert!(root.is_top());
    assert!(tree.is_project_root(root));
    assert!(!tree.is_project_root(node(&tree, PROD)));
    assert!(ptr::eq(tree.top_node(PROD, false).unwrap(), root));
    assert_eq!(tree.node_depth(PROD, false), Some(1));
    let fs_children = tree
        .inventory
        .iter()
        .filter(|(loc, _)| tree.fs_parent_of(loc).is_some_and(|p| p.location == PROD))
        .map(|(loc, _)| loc)
        .collect::<Vec<_>>();
    assert_eq!(fs_children, [FOO]);
    assert!(tree.is_descendant_of(META, root));
    let bundled = node(&tree, "node_modules/bundled");
    assert!(!tree.is_descendant_of(META, bundled));
    assert!(!node(&tree, PROD).is_top());
    assert_eq!(tree.ancestry(PROD).count(), 2);
    assert!(ptr::eq(tree.fs_parent_of(FOO).unwrap(), node(&tree, PROD)));
    assert!(ptr::eq(tree.fs_top_node(FOO).unwrap(), node(&tree, PROD)));
    for (loc, _) in tree.inventory.iter() {
        assert!(ptr::eq(tree.ancestry(loc).last().unwrap(), root));
    }
    assert!(!tree.ancestry(META).any(|n| n.name == "bundled"));
    assert!(!node(&tree, META).edges_out.contains_key("missing"));
    let selected = tree.query_selector_all("* #meta", "").unwrap();
    assert_eq!(selected.len(), 1);
    assert!(ptr::eq(selected[0].node.as_ref(), node(&tree, META)));
    let flags = tree.calc_dep_flags(Flags::default());
    assert!(flags["node_modules/extraneous"].extraneous);
    assert!(flags["node_modules/dev"].dev);
    assert!(flags["node_modules/optional"].optional);
    assert!(node(&tree, PROD).edges_out["peer"].peer());
    assert_eq!(
        node(&tree, PROD).edges_out["meta"].to.as_deref(),
        Some(META)
    );

    // test/node.js:194,198
    snapshot(&tree, 2, &[(META, 2, "bundled", "meta")], None);
    assert_eq!(tree.reparent(META, "").unwrap(), TOP);
    snapshot(&tree, 2, &[(TOP, 3, "bundled", "meta")], None);
    assert_eq!(node(&tree, TOP).version(), "1.2.3");
    let root = tree.root().unwrap();
    assert!(ptr::eq(tree.parent_of(TOP).unwrap(), root));
    assert!(ptr::eq(tree.ancestry(TOP).last().unwrap(), root));
    assert!(tree.inventory.has(node(&tree, TOP)));
    assert!(tree.inventory.get(META).is_none());
    assert_eq!(node(&tree, PROD).edges_out["meta"].to.as_deref(), Some(TOP));
    let pkg = json!({"name":"meta","version":"2.3.4","resolved":"newMeta","integrity":"newMeta",
        "peerDependencies":{"asdf":""},"peerDependenciesMeta":{"asdf":{"optional":true}}});
    tree.inventory.add(Node::new(META, pkg).unwrap());
    assert_eq!(tree.ancestry(META).last().unwrap().location, "");
    let assigned = tree
        .root_for_assignment(node(&tree, META), node(&tree, PROD))
        .unwrap();
    assert!(ptr::eq(assigned, tree.root().unwrap()));
    assert_eq!(tree.parent_of(META).unwrap().location, PROD);
    assert_eq!(tree.parent_of(TOP).unwrap().location, "");
    assert!(tree.inventory.has(node(&tree, TOP)));
    let alias_loc = format!("{META}/node_modules/metameta");
    let (alias, inherited) = tree.link_from_target(&alias_loc, node(&tree, TOP)).unwrap();
    assert!(ptr::eq(inherited, tree.root().unwrap()));
    assert!(tree.inventory.get(&alias_loc).is_none());
    assert_eq!(alias.target.as_deref(), Some(TOP));
    tree.inventory.add(alias);
    tree.reload_edges().unwrap();
    assert_eq!(tree.ancestry(META).nth(1).unwrap().location, PROD);
    assert_eq!(tree.ancestry(META).last().unwrap().location, "");
    assert_eq!(
        node(&tree, PROD).edges_out["meta"].to.as_deref(),
        Some(META)
    );
    assert_eq!(node(&tree, TOP).version(), "1.2.3");

    let target = tree.link(&alias_loc).unwrap().target();
    assert!(ptr::eq(target, node(&tree, TOP)));
    assert_eq!(tree.ancestry(&alias_loc).last().unwrap().location, "");
    assert_eq!(tree.ancestry(TOP).last().unwrap().location, "");
    assert_eq!(tree.parent_of(TOP).unwrap().location, "");
    assert!(tree.inventory.has(target));
    // test/node.js:244
    snapshot(
        &tree,
        2,
        &[(TOP, 1, "bundled", "meta"), (META, 2, "asdf", "newMeta")],
        Some(&alias_loc),
    );
    let old = tree.replace_with_child(TOP, META).unwrap();
    assert!(old.in_node_modules().is_none());
    assert!(!tree.inventory.has(&old));
    assert_eq!(old.location, "");
    assert_eq!(old.version(), "1.2.3");
    assert!(tree.inventory.get(META).is_none());
    assert_eq!(node(&tree, TOP).version(), "2.3.4");
    let moved = tree
        .link("node_modules/meta/node_modules/metameta")
        .unwrap();
    assert_eq!(moved.target().location, TOP);
    assert_eq!(moved.node().version(), "2.3.4");
    assert_eq!(node(&tree, PROD).edges_out["meta"].to.as_deref(), Some(TOP));
    // test/node.js:252,255 share exactly the same snapshot.
    let after = |tree: &Tree| {
        snapshot(
            tree,
            1,
            &[(TOP, 3, "asdf", "newMeta")],
            Some("node_modules/meta/node_modules/metameta"),
        );
    };
    after(&tree);
    let before = tree.lockfile_v3().unwrap();
    assert_eq!(before["packages"][TOP]["version"], "2.3.4");
    assert_eq!(tree.reparent(TOP, "").unwrap(), TOP);
    assert_eq!(tree.lockfile_v3().unwrap(), before);
    after(&tree);
    tree
}

#[test]
fn without_meta() {
    run(false);
}

#[test]
fn with_meta() {
    run(true);
}

#[test]
fn root_assignment_requires_live_inventory_members() {
    let tree = fixture(false);
    let other = fixture(false);
    let current = node(&tree, META);
    let foreign = node(&other, META);
    assert_eq!(current.location, foreign.location);
    let parent = node(&tree, PROD);
    assert!(tree.root_for_assignment(foreign, parent).is_err());
    let outsider = node(&other, PROD);
    assert!(tree.root_for_assignment(current, outsider).is_err());
    let alias = "node_modules/alias";
    assert!(tree.link_from_target(alias, foreign).is_err());
    assert!(tree.inventory.get(alias).is_none());
}

fn children(tree: &Tree, location: &str) -> usize {
    tree.inventory
        .iter()
        .filter(|(_, n)| n.in_node_modules() == Some(location))
        .count()
}

fn prod_link(tree: &mut Tree) -> Node {
    let target = Node::new(TARGET, node(tree, PROD).package.clone()).unwrap();
    tree.inventory.add(target);
    tree.reload_edges().unwrap();
    link(tree, PROD, TARGET)
}

#[test]
fn replacement_tests() {
    for metadata in [false, true] {
        let mut tree = run(metadata);
        let candidate = Node::new("", node(&tree, PROD).package.clone()).unwrap();
        assert!(tree.can_replace_with(PROD, &candidate, &[]));
        let count = children(&tree, PROD);
        let detached = tree.replace_node(PROD, candidate).unwrap();
        assert_eq!(children(&tree, PROD), count);
        assert_eq!(detached.get("").unwrap().name, "prod");
        assert_eq!(detached.iter().len(), 2);
        assert_eq!(detached.get("foo").unwrap().name, "foo");
        assert!(tree.inventory.get(FOO).is_none());
        assert_eq!(tree.ancestry(PROD).last().unwrap().name, "root");
        for (name, version) in [("notprod", "1.2.3"), ("prod", "2.3.4")] {
            let invalid = Node::new("", json!({"name":name,"version":version})).unwrap();
            assert!(!tree.can_replace_with(PROD, &invalid, &[]));
        }

        let root = Node::new("", tree.root().unwrap().package.clone()).unwrap();
        let original = tree.replace_node("", root).unwrap();
        assert_eq!(tree.root().unwrap().location, "");
        tree.replace_node("", original.get("").unwrap().clone())
            .unwrap();

        let alias = prod_link(&mut tree);
        assert!(tree.can_replace_with(PROD, &alias, &[]));
        let previous = tree.replace_node(PROD, alias).unwrap();
        assert_eq!(previous.iter().len(), 1);
        assert_eq!(children(&tree, PROD), 0);
        assert_eq!(children(&tree, TARGET), count);
        assert_eq!(tree.link(PROD).unwrap().target().location, TARGET);
        let prod = previous.get("").unwrap().clone();
        assert!(tree.can_replace_with(PROD, &prod, &[]));
        let removed = tree.replace_node(PROD, prod).unwrap();
        assert!(removed.get("").unwrap().target.is_none());
        assert!(tree.inventory.get(TARGET).is_none());
        assert!(node(&tree, PROD).target.is_none());
        assert_eq!(children(&tree, PROD), count);
    }
}

#[test]
fn children_follow_physical_owner_and_populated_targets_survive() {
    let mut tree = fixture(false);
    let alias = prod_link(&mut tree);
    let old = tree.replace_node(PROD, alias).unwrap();
    assert!(tree.inventory.get(META).is_none());
    let moved = "elsewhere/prod/node_modules/meta";
    assert_eq!(node(&tree, moved).version(), "1.2.3");
    assert_eq!(
        node(&tree, TARGET).edges_out["meta"].to.as_deref(),
        Some(moved)
    );
    assert!(tree
        .replace_node(PROD, old.get("").unwrap().clone())
        .is_err());
    assert_eq!(tree.link(PROD).unwrap().target().location, TARGET);
    assert_eq!(children(&tree, TARGET), 1);
}

#[test]
fn replacement_cannot_detach_a_shared_link_target() {
    let mut tree = fixture(false);
    let alias = prod_link(&mut tree);
    let other = link(&tree, "node_modules/other", TARGET);
    tree.inventory.add(other);
    tree.reload_edges().unwrap();
    let before = tree.lockfile_v3().unwrap();
    assert!(tree.replace_node(PROD, alias).is_err());
    assert_eq!(tree.lockfile_v3().unwrap(), before);
    let other = tree.link("node_modules/other").unwrap();
    assert_eq!(other.target().location, TARGET);
}

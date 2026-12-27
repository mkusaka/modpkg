//! PlaceDep's ancestry and shallow boundary in a nested workspace.
//! Models npm/cli workspaces/arborist/lib/{place-dep,deepest-nesting-target}.js.
use modpkg_arborist::{Arborist, CanPlaceDep, InstallStrategy, Node, Shrinkwrap, Tree};
use serde_json::json;

const GROUP: &str = "packages/group";
const MEMBER: &str = "packages/group/members/plugin";

fn project(peer: bool) -> Tree {
    let mut child = json!({"name":"plugin","version":"1.0.0"});
    let field = if peer {
        "peerDependencies"
    } else {
        "dependencies"
    };
    child[field] = json!({"host":"2"});
    let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":{
        "":{"name":"root","version":"1.0.0","workspaces":[GROUP,MEMBER],
            "dependencies":{"host":"1","plugin":"*"}},
        (GROUP):{"name":"group","version":"1.0.0"},
        (MEMBER):child,
        "node_modules/group":{"link":true,"resolved":GROUP},
        "node_modules/plugin":{"link":true,"resolved":MEMBER},
        "node_modules/host":{"version":"1.0.0"}
    }}))
    .unwrap();
    Arborist::load_from_shrinkwrap(lock, None).unwrap()
}

fn place(tree: &mut Tree, strategy: InstallStrategy) -> String {
    let request = tree.inventory.get(MEMBER).unwrap().edges_out["host"].clone();
    let dep = Node::new("node_modules/host", json!({"version":"2.0.0"})).unwrap();
    let location = tree
        .place_dep_with_options(&request, &dep, CanPlaceDep::default(), strategy)
        .unwrap();
    let edge = &tree.inventory.get(MEMBER).unwrap().edges_out["host"];
    assert_eq!(edge.to.as_deref(), Some(location.as_str()));
    assert!(tree.edge_valid(edge));
    let root = &tree.root().unwrap().edges_out["host"];
    assert_eq!(root.to.as_deref(), Some("node_modules/host"));
    assert!(tree.edge_valid(root));
    assert_eq!(
        tree.inventory.get("node_modules/host").unwrap().version(),
        "1.0.0"
    );
    location
}

#[test]
fn nested_peer_provider_uses_nearest_workspace_parent() {
    for strategy in [
        InstallStrategy::Hoisted,
        InstallStrategy::Linked,
        InstallStrategy::Shallow,
        InstallStrategy::Nested,
    ] {
        let mut tree = project(true);
        let parent = tree.deepest_nesting_target(MEMBER, "host").unwrap();
        assert_eq!(parent.location, GROUP);
        assert_eq!(
            place(&mut tree, strategy),
            format!("{GROUP}/node_modules/host")
        );
        assert!(tree
            .inventory
            .get(&format!("{MEMBER}/node_modules/host"))
            .is_none());
    }
}

#[test]
fn nested_ordinary_dependency_stays_local_only_under_nested() {
    for (strategy, owner) in [
        (InstallStrategy::Nested, MEMBER),
        (InstallStrategy::Shallow, GROUP),
        (InstallStrategy::Hoisted, GROUP),
        (InstallStrategy::Linked, GROUP),
    ] {
        let mut tree = project(false);
        assert_eq!(
            place(&mut tree, strategy),
            format!("{owner}/node_modules/host")
        );
        if strategy == InstallStrategy::Linked {
            let plan = tree
                .isolated_tree(Default::default(), &Default::default())
                .unwrap();
            let first = &plan.links["node_modules/host"];
            let second = &plan.links[&format!("{MEMBER}/node_modules/host")];
            assert_ne!(first, second);
            assert_eq!(plan.packages[first], "node_modules/host");
            assert_eq!(plan.packages[second], format!("{GROUP}/node_modules/host"));
        }
    }
}

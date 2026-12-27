//! npm/cli Arborist build-ideal-tree.js peer-dep-cycle fixtures. Repeat each
//! mutation against a fresh graph and a v2 lock populated with the original cycle.
use modpkg_arborist::{Arborist, Edge, Error, Shrinkwrap, Tree};
use serde_json::{json, Value};

const ROOT: &str = "@isaacs/peer-dep-cycle";
const A: &str = "@isaacs/peer-dep-cycle-a";
const B: &str = "@isaacs/peer-dep-cycle-b";
const C: &str = "@isaacs/peer-dep-cycle-c";
const TARBALL: &str =
    "https://registry.npmjs.org/@isaacs/peer-dep-cycle-b/-/peer-dep-cycle-b-2.0.0.tgz";

fn metadata(name: &str, spec: &str) -> Value {
    let major = match spec {
        "1" | "1.x" | "1.0.0" => "1",
        "2" | "2.x" | "2.0.0" | "latest" | TARBALL => "2",
        _ => panic!("unsupported request {name}@{spec}"),
    };
    let mut pkg = json!({"name":name,"version":format!("{major}.0.0")});
    let next = match name {
        ROOT => {
            pkg["dependencies"] = json!({(A):"1"});
            return pkg;
        }
        A => B,
        B => C,
        C => A,
        _ => panic!("unexpected request {name}"),
    };
    pkg["peerDependencies"] = json!({(next):major});
    if name == B && major == "2" {
        pkg["resolved"] = TARBALL.into();
    }
    pkg
}

fn registry(edge: &Edge) -> Result<Value, Error> {
    Ok(metadata(&edge.name, &edge.spec))
}

fn prior(nested: bool) -> Tree {
    let mut lock = json!({"lockfileVersion":2,"requires":true,"packages":{}});
    for name in [A, B, C] {
        lock["packages"][format!("node_modules/{name}")] = metadata(name, "1");
    }
    if nested {
        lock["packages"][""] =
            json!({"name":"@isaacs/peer-dep-nested","version":"1.0.0","dependencies":{(ROOT):"1"}});
        lock["packages"][format!("node_modules/{ROOT}")] = metadata(ROOT, "1");
    } else {
        lock["packages"][""] = metadata(ROOT, "1");
    }
    Arborist::load_from_shrinkwrap(Shrinkwrap::from_json(lock).unwrap(), None).unwrap()
}

fn assert_group(tree: &Tree, prefix: &str, version: &str) {
    for name in [A, B, C] {
        let loc = format!("{prefix}node_modules/{name}");
        let node = tree
            .inventory
            .get(&loc)
            .unwrap_or_else(|| panic!("missing {loc}"));
        assert_eq!(node.version.as_deref(), Some(version), "{loc}");
        let edge = node.edges_out.values().next().unwrap();
        assert!(tree.edge_valid(edge), "{edge:?}");
        assert_eq!(
            edge.to.as_deref(),
            Some(format!("{prefix}node_modules/{}", edge.name).as_str())
        );
    }
}

fn direct(locked: bool) {
    let prior = locked.then(|| prior(false));
    let arb = Arborist::new(".");
    let build = |deps: Value, update: &[String]| {
        arb.build_ideal_tree_at(
            json!({"name":ROOT,"version":"1.0.0","dependencies":deps}),
            prior.as_ref(),
            update,
            registry,
        )
    };
    for requests in [vec![], vec![A.into()]] {
        let tree = build(json!({(A):"1"}), &requests).unwrap();
        assert_group(&tree, "", "1.0.0");
    }
    let upgraded = build(json!({(A):"2.x"}), &[A.into()]).unwrap();
    assert_group(&upgraded, "", "2.0.0");
    let incompatible = json!({(A):"1",(B):"2.x"});
    assert_eq!(
        build(incompatible.clone(), &[B.into()]).unwrap_err().code,
        "ERESOLVE"
    );
    let legacy = Arborist::new(".")
        .with_legacy_peer_deps(true)
        .build_ideal_tree_at(
            json!({"dependencies":incompatible}),
            prior.as_ref(),
            &[B.into()],
            registry,
        )
        .unwrap();
    assert_eq!(legacy.inventory.iter().len(), 3);
    for (name, version) in [(A, "1.0.0"), (B, "2.0.0")] {
        let node = legacy
            .inventory
            .get(&format!("node_modules/{name}"))
            .unwrap();
        assert_eq!(node.version.as_deref(), Some(version));
    }
    let changed = build(json!({(B):"latest"}), &[B.into()]).unwrap();
    assert_group(&changed, "", "2.0.0");
    assert_eq!(build(json!({}), &[]).unwrap().inventory.iter().len(), 1);
}

#[test]
fn direct_fresh() {
    direct(false);
}
#[test]
fn direct_locked() {
    direct(true);
}

fn nested(locked: bool) {
    let prior = locked.then(|| prior(true));
    let build = |mut deps: Value, update: &[String]| {
        deps[ROOT] = "1".into();
        Arborist::build_ideal_tree_with_updates(
            json!({"name":"@isaacs/peer-dep-nested","version":"1.0.0","dependencies":deps}),
            prior.as_ref(),
            update,
            registry,
        )
    };
    assert_group(&build(json!({}), &[]).unwrap(), "", "1.0.0");
    for (deps, update) in [
        (json!({(A):"2.x"}), vec![A.into()]),
        (json!({(A):"2.x",(B):TARBALL}), vec![A.into(), B.into()]),
        (json!({(C):"2.x"}), vec![C.into()]),
    ] {
        let tree = build(deps, &update).unwrap();
        assert_group(&tree, "", "2.0.0");
        assert_group(&tree, &format!("node_modules/{ROOT}/"), "1.0.0");
        assert_eq!(tree.inventory.iter().len(), 8);
    }
    assert_eq!(
        build(json!({(A):"1.x",(C):"2.x"}), &[A.into(), C.into()])
            .unwrap_err()
            .code,
        "ERESOLVE"
    );
}

#[test]
fn nested_fresh() {
    nested(false);
}
#[test]
fn nested_locked() {
    nested(true);
}

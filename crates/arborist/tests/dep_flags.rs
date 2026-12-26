// Translated from test/calc-dep-flags.js (no reset) and test/optional-set.js.
use indexmap::IndexSet;
use modpkg_arborist::{Arborist, Flags, Shrinkwrap, Tree};
use serde_json::{json, Value};

fn graph(packages: Value) -> Tree {
    let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":packages})).unwrap();
    Arborist::load_from_shrinkwrap(lock, None).unwrap()
}

#[test]
fn no_reset() {
    let tree =
        graph(json!({"":{"dependencies":{"foo":""}},"node_modules/foo":{"version":"1.2.3"}}));
    let flags = tree.calc_dep_flags(Flags {
        dev: true,
        peer: true,
        dev_optional: true,
        ..Default::default()
    });
    for loc in ["", "node_modules/foo"] {
        assert!(flags[loc].dev);
        assert!(!flags[loc].optional);
        assert!(!flags[loc].extraneous);
    }
}

#[test]
fn optional_branch() {
    let tree = graph(json!({
        "":{"dependencies":{"a":"","c":""},"optionalDependencies":{"i":""}},
        "node_modules/a":{"optionalDependencies":{"o":""}},
        "node_modules/b":{"dependencies":{"c":""}},
        "node_modules/c":{"optionalDependencies":{"b":""}},
        "node_modules/o":{"dependencies":{"m":""},"optionalDependencies":{"i":""}},
        "node_modules/m":{"optionalDependencies":{"n":""}},
        "node_modules/n":{},
        "node_modules/i":{"dependencies":{"j":""}},
        "node_modules/j":{}
    }));
    let flags = tree.calc_dep_flags(Flags::default());
    for (node, expected) in [
        ("j", vec!["j", "i"]),
        ("o", vec!["o", "m", "n"]),
        ("m", vec!["o", "m", "n"]),
        ("b", vec!["b"]),
    ] {
        let location = format!("node_modules/{node}");
        assert!(flags[location.as_str()].optional);
        let set = tree.optional_set(&location, &IndexSet::new()).unwrap();
        assert_eq!(set.len(), expected.len());
        for name in expected {
            assert!(set.contains(&format!("node_modules/{name}")));
        }
    }
}

#[test]
fn inert_external_dependents() {
    let tree = graph(json!({
        "":{"optionalDependencies":{"opt-p":"","opt-q":""}},
        "node_modules/opt-p":{"dependencies":{"shared-dep":""}},
        "node_modules/opt-q":{"dependencies":{"shared-dep":""}},
        "node_modules/shared-dep":{}
    }));
    let first = tree
        .optional_set("node_modules/opt-p", &IndexSet::new())
        .unwrap();
    assert!(first.contains("node_modules/opt-p"));
    assert!(!first.contains("node_modules/shared-dep"));
    let second = tree.optional_set("node_modules/opt-q", &first).unwrap();
    assert!(second.contains("node_modules/opt-q"));
    assert!(second.contains("node_modules/shared-dep"));
    assert_eq!(second.len(), 2);
}

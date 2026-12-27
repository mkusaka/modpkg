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

// Port of "flag stuff" in workspaces/arborist/test/calc-dep-flags.js.
#[test]
fn overlap_propagates_through_shared_children_and_links() {
    let tree = graph(json!({
        "":{"dependencies":{"prod":"*"},"devDependencies":{"dev":"*"},"optionalDependencies":{"optional":"*"},"peerDependencies":{"peer":"*"}},
        "node_modules/prod":{"dependencies":{"proddep":"*"}},
        "node_modules/proddep":{"dependencies":{"proddep":"*"}},
        "node_modules/dev":{"dependencies":{"devdep":"*"}},
        "node_modules/devdep":{"dependencies":{"devoptional":"*","proddep":"*","linky":"*"},"optionalDependencies":{"devandoptional":"*"}},
        "node_modules/optional":{"dependencies":{"devoptional":"*"}},
        "node_modules/devoptional":{"dependencies":{"shared":"*"}},
        "node_modules/shared":{},
        "node_modules/devandoptional":{},
        "node_modules/linky":{"link":true,"resolved":"y/z"},
        "y/z":{"name":"linky","dependencies":{"linklink":"*"}},
        "node_modules/linklink":{"link":true,"resolved":"other"},
        "other":{"name":"linklink"},
        "node_modules/peer":{"dependencies":{"peerdep":"*"}},
        "node_modules/peerdep":{}
    }));
    let flags = tree.calc_dep_flags(Flags::default());
    assert_eq!(flags["node_modules/proddep"], Flags::default());
    for path in ["node_modules/devoptional", "node_modules/shared"] {
        assert_eq!(
            flags[path],
            Flags {
                dev_optional: true,
                ..Default::default()
            }
        );
    }
    for path in [
        "node_modules/linky",
        "y/z",
        "node_modules/linklink",
        "other",
    ] {
        assert_eq!(
            flags[path],
            Flags {
                dev: true,
                ..Default::default()
            }
        );
    }
    assert_eq!(
        flags["node_modules/devandoptional"],
        Flags {
            dev: true,
            optional: true,
            ..Default::default()
        }
    );
    assert!(flags["node_modules/peerdep"].peer);
}

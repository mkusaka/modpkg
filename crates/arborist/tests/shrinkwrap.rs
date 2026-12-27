use modpkg_arborist::{Arborist, Shrinkwrap};
use serde_json::json;

#[test]
fn errors_on_a_lockfile_version_newer_than_supported() {
    // workspaces/arborist/test/shrinkwrap.js
    let err = Shrinkwrap::from_json(
        json!({"name":"x","version":"1.0.0","lockfileVersion":5,"requires":true,"packages":{}}),
    )
    .unwrap_err();
    assert_eq!(err.code, "ELOCKFILEVERSION");
}

#[test]
fn alias_and_dev_flags_preserved_in_v3() {
    let root = json!({"name":"app","version":"1.0.0","devDependencies":{"alias":"npm:real@1"}});
    let tree=Arborist::build_ideal_tree(root.clone(),|_|Ok(json!({
        "name":"real","version":"1.0.0","license":{"type":"ISC"},"resolved":"https://registry.example/real",
        "_integrity":"sha512-fixture","devDependencies":{"ignore":"*"},"scripts":{"postinstall":"true"}
    }))).unwrap();
    let lock = tree.lockfile_v3().unwrap();
    assert_eq!(
        lock,
        json!({"name":"app","version":"1.0.0","lockfileVersion":3,"requires":true,"packages":{
            "":root,"node_modules/alias":{"name":"real","version":"1.0.0","resolved":"https://registry.example/real",
            "integrity":"sha512-fixture","dev":true,"license":"ISC","hasInstallScript":true}
        }})
    );
    let reloaded =
        Arborist::load_from_shrinkwrap(Shrinkwrap::from_json(lock.clone()).unwrap(), None).unwrap();
    assert_eq!(reloaded.lockfile_v3().unwrap(), lock);
}

#[test]
fn refuses_patch_downgrade() {
    let lock=Shrinkwrap::from_json(json!({"lockfileVersion":4,"packages":{
        "":{"dependencies":{"a":"1"}},"node_modules/a":{"version":"1.0.0","patched":{"integrity":"sha512-fixture"}}
    }})).unwrap();
    let tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
    assert_eq!(tree.lockfile_v3().unwrap_err().code, "ELOCKFILEVERSION");
}

#[test]
fn legacy_requires_and_nested_dependencies_become_package_table() {
    let legacy = json!({"name":"root","version":"1.0.0","lockfileVersion":1,"requires":true,
        "dependencies":{"a":{"version":"1.0.0","requires":{"b":"2","c":"1"},"dependencies":{"b":{"version":"2.0.0"}}},
        "c":{"version":"1.0.0","optional":true}}
    });
    let root = json!({"name":"root","version":"1.0.0","dependencies":{"a":"1"}});
    let tree =
        Arborist::load_from_shrinkwrap(Shrinkwrap::from_json(legacy).unwrap(), Some(root)).unwrap();
    let lock = tree.lockfile().unwrap();
    assert_eq!(lock["lockfileVersion"], 3);
    assert!(lock.get("dependencies").is_none());
    assert_eq!(
        lock["packages"]["node_modules/a"]["dependencies"],
        json!({"b":"2"})
    );
    assert_eq!(
        lock["packages"]["node_modules/a"]["optionalDependencies"],
        json!({"c":"1"})
    );
    assert_eq!(
        lock["packages"]["node_modules/a/node_modules/b"]["version"],
        "2.0.0"
    );
}

#[test]
fn v2_is_superset_of_v1_and_v3() {
    let data = json!({"name":"app","lockfileVersion":2,"requires":true,"custom":{"persist":true},
        "packages":{"":{"name":"app","dependencies":{"a":"1"},"extra":5},"node_modules/a":{"version":"1.2.3","vendor":"abc","dependencies":{"b":"1"}},"node_modules/a/node_modules/b":{"version":"1.1.0"}}});
    let tree =
        Arborist::load_from_shrinkwrap(Shrinkwrap::from_json(data.clone()).unwrap(), None).unwrap();
    let dual = tree.lockfile().unwrap();
    let modern = tree.lockfile_v3().unwrap();
    let legacy = tree.lockfile_with_version(Some(1)).unwrap();
    assert_eq!(legacy["lockfileVersion"], 1);
    assert_eq!(legacy["dependencies"], dual["dependencies"]);
    assert!(legacy.get("packages").is_none());
    assert_eq!(tree.lockfile_with_version(Some(3)).unwrap(), modern);
    assert!(tree.lockfile_with_version(Some(5)).is_err());
    assert_eq!(dual["lockfileVersion"], 2);
    assert_eq!(dual["packages"], modern["packages"]);
    assert_eq!(dual["packages"], data["packages"]);
    assert_eq!(dual["custom"], data["custom"]);
    assert!(modern.get("dependencies").is_none());
    assert_eq!(
        dual["dependencies"],
        json!({"a":{"version":"1.2.3","requires":{"b":"1"},"dependencies":{"b":{"version":"1.1.0"}}}})
    );
}

#[test]
fn render_preserves_bom_indentation_newlines_and_unchanged_bytes() {
    let reference = "\u{feff}{\r\n\t\"version\": \"1.0.0\",\r\n\t\"name\": \"app\"\r\n}";
    assert_eq!(
        Shrinkwrap::render(
            &json!({"name":"app","version":"1.0.0"}),
            reference.as_bytes()
        )
        .unwrap(),
        reference
    );
    let rendered=Shrinkwrap::render(&json!({"version":"1.0.1","name":"app","bin":{"app":"app.js"},"dev":true,"dependencies":{"other":"1"}}),reference.as_bytes()).unwrap();
    assert_eq!(
        rendered,
        "\u{feff}{\r\n\t\"name\": \"app\",\r\n\t\"version\": \"1.0.1\",\r\n\t\"dev\": true,\r\n\t\"dependencies\": {\r\n\t\t\"other\": \"1\"\r\n\t},\r\n\t\"bin\": {\r\n\t\t\"app\": \"app.js\"\r\n\t}\r\n}\r\n"
    );
}

#[test]
fn preserve_directory_name_on_unnamed_npm_project() {
    let original = json!({"name":"folder","lockfileVersion":3,"requires":true,"packages":{}});
    let tree = Arborist::load_from_shrinkwrap(
        Shrinkwrap::from_json(original.clone()).unwrap(),
        Some(json!({})),
    )
    .unwrap();
    assert_eq!(tree.lockfile().unwrap(), original);
    let root =
        json!({"name":"@example/my-cli","funding":"https://example.invalid","bin":"./index.js"});
    let tree = Arborist::build_ideal_tree(root, |_| panic!("no dependencies")).unwrap();
    let lock = tree.lockfile().unwrap();
    assert_eq!(
        lock["packages"][""]["funding"],
        json!({"url":"https://example.invalid"})
    );
    assert_eq!(lock["packages"][""]["bin"], json!({"my-cli":"index.js"}));
}

#[test]
fn empty_legacy_lock_has_no_dependency_table() {
    let data = json!({"name":"app","version":"1.0.0","lockfileVersion":1,"requires":true});
    let tree =
        Arborist::load_from_shrinkwrap(Shrinkwrap::from_json(data.clone()).unwrap(), None).unwrap();
    assert_eq!(tree.lockfile_with_version(Some(1)).unwrap(), data);
}

// npm/cli uses json-stringify-nice for package locations and bin keys.
// Reduced from the Axios and jQuery lockfiles.
#[test]
fn english_order_for_package_names_and_bin_keys() {
    let lock = json!({"packages":{
        "node_modules/string-argv":{},
        "node_modules/string_decoder":{},
        "node_modules/requirejs":{"bin":{"r.js":"bin/r.js","r_js":"bin/r.js","R.js":"bin/r.js"}},
        "node_modules/ab":{},
        "node_modules/Aa":{}
    }});
    let rendered = Shrinkwrap::render(&lock, b"{}").unwrap();
    let result: serde_json::Value = serde_json::from_str(&rendered).unwrap();
    let names: Vec<_> = result["packages"]
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(
        names,
        [
            "node_modules/Aa",
            "node_modules/ab",
            "node_modules/requirejs",
            "node_modules/string_decoder",
            "node_modules/string-argv"
        ]
    );
    let bins: Vec<_> = result["packages"]["node_modules/requirejs"]["bin"]
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(bins, ["r_js", "r.js", "R.js"]);
}

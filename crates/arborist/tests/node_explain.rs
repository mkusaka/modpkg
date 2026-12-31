//! npm/cli workspaces/arborist/test/node.js:1684.
use modpkg_arborist::node::explain::Explainer;
use modpkg_arborist::{Arborist, Error, Node, Shrinkwrap, Tree};
use serde_json::{json, Value};
use std::{path::Path, rc::Rc};

fn graph(packages: Value) -> Tree {
    let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":packages})).unwrap();
    Arborist::load_from_shrinkwrap(lock, None).unwrap()
}

fn dependency(name: &str, spec: &str, from: &Value) -> Value {
    json!({"name":name,"spec":spec,"type":"prod","from":from})
}

fn why(name: &str, version: &str, parents: &[Value]) -> Value {
    json!({
        "name":name,"version":version,"isWorkspace":false,
        "location":format!("node_modules/{name}"),"dependents":parents
    })
}

#[test]
fn explain_yourself() {
    let base = Path::new("/some/path");
    let mut tree = graph(json!({
        "":{"dependencies":{"x":"1","y":"2"}},
        "node_modules/x":{"version":"1.2.3"},
        "node_modules/y":{"version":"2.3.4","dependencies":{"z":"3"}},
        "node_modules/y/node_modules/z":{"version":"3.4.5","dependencies":{"a":"4"}},
        "node_modules/y/node_modules/z/node_modules/a":{"version":"4.5.6"}
    }));
    let explain = Explainer::new(&tree, base);
    let root = explain.explain("").unwrap();
    assert_eq!(*root, json!({"location":base}));
    assert!(Rc::ptr_eq(&root, &explain.explain("").unwrap()));
    let x = explain.explain("node_modules/x").unwrap();
    assert_eq!(*x, why("x", "1.2.3", &[dependency("x", "1", &root)]));
    let source = graph(json!({"":{"name":"x","version":"1.2.3"}}));
    let virtual_root = Explainer::new(&source, Path::new("/virtual-root"))
        .with_source(&explain, "node_modules/x")
        .unwrap();
    assert!(Rc::ptr_eq(&x, &virtual_root.explain("").unwrap()));

    let y = why("y", "2.3.4", &[dependency("y", "2", &root)]);
    let mut z = why("z", "3.4.5", &[dependency("z", "3", &y)]);
    let z_loc = "node_modules/y/node_modules/z";
    z["location"] = z_loc.into();
    let a_loc = "node_modules/y/node_modules/z/node_modules/a";
    let mut a = why("a", "4.5.6", &[dependency("a", "4", &z)]);
    a["location"] = a_loc.into();
    assert_eq!(*explain.explain("node_modules/y").unwrap(), y);
    assert_eq!(*explain.explain(z_loc).unwrap(), z);
    assert_eq!(*explain.explain(a_loc).unwrap(), a);

    for loc in ["node_modules/y", a_loc] {
        let mut pkg = tree.inventory.get(loc).unwrap().package.clone();
        pkg["dependencies"]["b"] = "1.2.3".into();
        tree.inventory.add(Node::new(loc, pkg).unwrap());
    }
    let b = "node_modules/b";
    let pkg = json!({"name":"b","version":"9.9.9"});
    tree.inventory.add(Node::new(b, pkg.clone()).unwrap());
    tree.reload_edges().unwrap();
    let invalid = Explainer::new(&tree, base);
    assert_eq!(*invalid.explain(b).unwrap(), why("b", "9.9.9", &[]));

    let mut pkg_root = tree.root().unwrap().package.clone();
    pkg_root["dependencies"]["b"] = "1.2.3".into();
    tree.inventory.add(Node::new("", pkg_root).unwrap());
    tree.reload_edges().unwrap();
    let explain = Explainer::new(&tree, base);
    let mut edge = dependency("b", "1.2.3", &root);
    edge["error"] = "INVALID".into();
    assert_eq!(*explain.explain(b).unwrap(), why("b", "9.9.9", &[edge]));
    let other = graph(json!({"":{"dependencies":{"b":"9"}},"node_modules/b":pkg}));
    let origin = Explainer::new(&other, Path::new("/virtual-root"));
    let edge = &other.root().unwrap().edges_out["b"];
    let hypothetical = explain.explain_via(b, &origin, edge).unwrap();
    let dep = dependency("b", "9", &json!({"location":"/virtual-root"}));
    assert_eq!(hypothetical, why("b", "9.9.9", &[dep]));
    cycle();
    virtual_source();
    errors();
    workspace();
}

fn cycle() {
    let graph = graph(json!({
        "":{"name":"cycle-root","dependencies":{"c":"1"}},
        "node_modules/a":{"version":"1.1.1","dependencies":{"b":"1"}},
        "node_modules/b":{"version":"1.1.1","dependencies":{"a":"1"}},
        "node_modules/c":{"version":"1.1.1","dependencies":{"a":"1"}}
    }));
    let explain = Explainer::new(&graph, Path::new("/cy/cle"));
    let first = json!({"name":"b","version":"1.1.1"});
    let root = json!({"location":"/cy/cle"});
    let c = why("c", "1.1.1", &[dependency("c", "1", &root)]);
    // The cyclic reference is first because b was inserted before c.
    let parents = [dependency("a", "1", &first), dependency("a", "1", &c)];
    let a = why("a", "1.1.1", &parents);
    let b = why("b", "1.1.1", &[dependency("b", "1", &a)]);
    assert_eq!(*explain.explain("node_modules/b").unwrap(), b);
}

fn virtual_source() {
    let real = graph(json!({
        "":{"dependencies":{"a":"1"}},
        "node_modules/a":{"version":"1.2.3","dependencies":{"b":"1"}},
        "node_modules/b":{"version":"1.2.3","dependencies":{"c":"1","d":"1"}}
    }));
    let virtual_tree = graph(json!({
        "":{"name":"b","version":"1.2.3","dependencies":{"c":"1","d":"1"}},
        "node_modules/c":{"version":"1.2.3","dependencies":{"d":"1"}},
        "node_modules/d":{"version":"1.2.3"}
    }));
    let base = Path::new("/project");
    let actual = Explainer::new(&real, base);
    let group = Explainer::new(&virtual_tree, Path::new("/virtual-root"))
        .with_source(&actual, "node_modules/b")
        .unwrap();
    let edge = &virtual_tree
        .inventory
        .get("node_modules/c")
        .unwrap()
        .edges_out["d"];
    let result = group.explain_via("node_modules/d", &group, edge).unwrap();
    let installing = json!({"name":"b","version":"1.2.3","path":base.join("node_modules/b")});
    let root = json!({"location":base});
    let a = why("a", "1.2.3", &[dependency("a", "1", &root)]);
    let b = why("b", "1.2.3", &[dependency("b", "1", &a)]);
    let mut c = why("c", "1.2.3", &[dependency("c", "1", &b)]);
    c["whileInstalling"] = installing.clone();
    let mut d = why("d", "1.2.3", &[dependency("d", "1", &c)]);
    d["whileInstalling"] = installing;
    assert_eq!(result, d);
}

fn errors() {
    let mut tree = graph(json!({"":{}}));
    let pkg = json!({"name":"bad","version":"node"});
    let mut bad = Node::new("node_modules/bad", pkg.clone()).unwrap();
    bad.errors.push(Error::new("EINVALID", "bad node"));
    tree.inventory.add(bad);
    let missing = json!({"noname":"bad","noversion":"node"});
    let invalid = Node::new("node_modules/noname", missing).unwrap();
    tree.inventory.add(invalid);
    let explain = Explainer::new(&tree, Path::new("/bad/nodes"));
    let bad = explain.explain("node_modules/bad").unwrap();
    assert_eq!(bad["package"], pkg);
    assert_eq!(bad["name"], "bad");
    assert_eq!(bad["version"], "node");
    assert_eq!(bad["errors"][0]["message"], "bad node");
    // npm/cli 7acc3775 test/node.js "explain yourself": JSON.stringify
    // does not enumerate the message of new Error('bad node').
    let command = explain.command_node("node_modules/bad").unwrap();
    assert_eq!(command["package"]["name"], "bad");
    assert_eq!(command["package"]["version"], "node");
    assert_eq!(command["errors"], json!([{}]));
    let absent = explain.explain("node_modules/noname").unwrap();
    assert_eq!(absent["package"]["noname"], "bad");
    assert_eq!(absent["package"]["noversion"], "node");
    assert_eq!(
        absent["errors"][0]["message"],
        "invalid package: lacks name and/or version"
    );
}

fn workspace() {
    let tree = graph(json!({
        "":{"name":"project-root","version":"1.0.0","workspaces":["a"]},
        "a":{"name":"a","version":"1.0.0"},
        "node_modules/a":{"link":true,"resolved":"a"}
    }));
    let base = Path::new("/some/path");
    let explain = Explainer::new(&tree, base);
    let expected = json!({
        "name":"a","version":"1.0.0","location":"a","isWorkspace":true,
        "dependents":[],"linksIn":[{
            "name":"a","version":"1.0.0","location":"node_modules/a","isWorkspace":true,
            "dependents":[{"type":"workspace","name":"a",
                "spec":format!("file:{}",base.join("a").display()),"from":{"location":base}}]
        }]
    });
    assert_eq!(*explain.explain("a").unwrap(), expected);
}

// npm/cli 7acc3775 test/node.js "explain yourself", extended with
// lib/node.js [_explain] forwarding the requested edge to incoming links.
#[test]
fn explain_link_to_an_installed_package_with_and_without_a_requested_edge() {
    let tree = graph(json!({
        "":{"dependencies":{"foo":"1","alias":"file:node_modules/foo"}},
        "node_modules/foo":{"version":"1.0.0"},
        "node_modules/alias":{"link":true,"resolved":"node_modules/foo"}
    }));
    let explain = Explainer::new(&tree, Path::new("/some/path"));
    let why = explain.command_node("node_modules/foo").unwrap();
    let link = &why["linksIn"][0];
    assert_eq!(link["location"], "node_modules/alias");
    assert_eq!(link["dependents"][0]["name"], "alias");

    let edge = &tree.root().unwrap().edges_out["foo"];
    let via = explain
        .explain_via("node_modules/foo", &explain, edge)
        .unwrap();
    assert_eq!(via["linksIn"][0]["dependents"][0]["name"], "foo");
}

// npm/cli 7acc3775 lib/node.js isWorkspace uses the case-insensitive
// edgesOut map even when the installed package changed its spelling.
#[test]
fn explain_workspace_after_case_only_manifest_change() {
    let mut tree = graph(json!({
        "":{"name":"project","workspaces":["a"]},
        "a":{"name":"a","version":"1.0.0"},
        "node_modules/a":{"link":true,"resolved":"a"}
    }));
    let mut target = tree.inventory.delete("a").unwrap();
    target.package["name"] = json!("A");
    tree.inventory.add(target);
    let explain = Explainer::new(&tree, Path::new("/some/path"));
    let why = explain.explain("a").unwrap();
    assert_eq!(why["name"], "A");
    assert_eq!(why["isWorkspace"], true);
    assert_eq!(why["linksIn"][0]["isWorkspace"], true);
}

// npm/cli 7acc3775 lib/node.js [_explain] + isTop. Keep the installed
// alias for a regular child but use the manifest name for physical tops.
#[test]
fn explain_uses_package_names_for_filesystem_tops_and_orphans() {
    let mut tree = graph(json!({"":{}}));
    let cases = [
        ("node_modules/alias", "real", "alias"),
        ("node_modules/alias/pkg", "other", "other"),
        (
            "node_modules/missing/node_modules/child",
            "actual",
            "actual",
        ),
    ];
    for (path, name, _) in cases {
        let package = json!({"name":name,"version":"1.0.0"});
        tree.inventory.add(Node::new(path, package).unwrap());
    }
    let explain = Explainer::new(&tree, Path::new("/some/path"));
    for (path, _, expected) in cases {
        assert_eq!(explain.explain(path).unwrap()["name"], expected);
        assert_eq!(explain.command_node(path).unwrap()["name"], expected);
    }
}

// npm/cli 7acc3775 lib/node.js [_explain] and isProjectRoot. Invalid
// requests from a linked project's physical root still explain a child.
#[test]
fn explain_keeps_invalid_edges_from_the_project_link_target() {
    let mut tree = graph(json!({
        "":{"name":"project"},
        "physical":{"name":"project","version":"1.0.0","dependencies":{"dep":"2"}},
        "physical/node_modules/dep":{"version":"1.0.0"}
    }));
    let mut root = tree.root().unwrap().clone();
    root.target = Some("physical".into());
    tree.inventory.add(root);
    tree.reload_edges().unwrap();

    let base = Path::new("/tree");
    let explain = Explainer::new(&tree, base);
    let target = json!({"location":base.join("physical")});
    assert_eq!(*explain.explain("").unwrap(), json!({"location":base}));
    assert_eq!(*explain.explain("physical").unwrap(), target);
    let why = explain.explain("physical/node_modules/dep").unwrap();
    assert_eq!(why["dependents"][0]["error"], "INVALID");
    assert_eq!(why["dependents"][0]["from"], target);
}

// npm/cli@7acc3775 lib/node.js [_explain], extending test/node.js "errors".
// A slot supplies the display name only. It cannot repair an invalid package.
#[test]
fn explained_actual_errors_keep_the_manifest_name_as_read() {
    use std::fs;

    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("package.json"), "{}").unwrap();
    let path = tmp.path().join("node_modules/a");
    fs::create_dir_all(&path).unwrap();
    for pkg in [
        json!({"version":"1.0.0"}),
        json!({"name":null,"version":"1.0.0"}),
        json!({"name":"","version":"1.0.0"}),
    ] {
        fs::write(path.join("package.json"), pkg.to_string()).unwrap();
        let tree = Arborist::new(tmp.path()).load_actual().unwrap();
        let explain = Explainer::new(&tree, tmp.path());
        let why = explain.explain("node_modules/a").unwrap();
        assert_eq!(why["name"], "a");
        assert_eq!(why["package"], pkg);
        assert_eq!(
            why["errors"][0]["message"],
            "invalid package: lacks name and/or version"
        );
        let command = explain.command_node("node_modules/a").unwrap();
        assert_eq!(command["errors"], json!([{}]));
        assert_eq!(command["package"], pkg);
    }
}

#[cfg(unix)]
#[test]
fn a_nameless_link_target_has_no_top_level_display_name() {
    use std::{fs, os::unix::fs::symlink};

    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(root.join("package.json"), "{}").unwrap();
    fs::create_dir(root.join("lib")).unwrap();
    fs::create_dir(root.join("node_modules")).unwrap();
    fs::write(root.join("lib/package.json"), r#"{"version":"1.0.0"}"#).unwrap();
    symlink("../lib", root.join("node_modules/b")).unwrap();
    let tree = Arborist::new(root).load_actual().unwrap();
    let explain = Explainer::new(&tree, root);
    assert_eq!(explain.explain("lib").unwrap()["name"], Value::Null);
    assert_eq!(explain.command_node("lib").unwrap()["name"], Value::Null);
    assert_eq!(explain.command_node("node_modules/b").unwrap()["name"], "b");
}

// npm/cli@7acc3775 lib/node.js [_explain] and build-ideal-tree.js #virtualRoot.
// npm 11.21.3 keeps null values and omits undefined ones in whileInstalling.
#[test]
fn virtual_source_uses_only_the_manifest_fields_present_on_disk() {
    use std::fs;

    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("package.json"), "{}").unwrap();
    let path = tmp.path().join("node_modules/source");
    fs::create_dir_all(&path).unwrap();
    let group = graph(json!({"":{},"node_modules/child":{"version":"1.0.0"}}));
    for pkg in [
        json!({}),
        json!({"version":"1.0.0"}),
        json!({"name":null,"version":"1.0.0"}),
        json!({"name":""}),
        json!({"name":"demo","version":null}),
    ] {
        fs::write(path.join("package.json"), pkg.to_string()).unwrap();
        let tree = Arborist::new(tmp.path()).load_actual().unwrap();
        let actual = Explainer::new(&tree, tmp.path());
        let why = actual.explain("node_modules/source").unwrap();
        assert_eq!(why.get("version"), pkg.get("version"));
        let virtual_root = Explainer::new(&group, tmp.path())
            .with_source(&actual, "node_modules/source")
            .unwrap();
        let child = virtual_root.explain("node_modules/child").unwrap();
        let mut expected = pkg;
        expected["path"] = json!(path);
        assert_eq!(child["whileInstalling"], expected);
    }
}

// npm/cli@7acc3775 lib/node.js [_explain] tests packageName truthiness.
// Top nodes report the value itself. Children report the install name.
#[test]
fn explanation_preserves_truthy_package_names_without_flagging_them_missing() {
    let tmp = tempfile::tempdir().unwrap();
    let arb = Arborist::new(tmp.path());
    for name in [
        json!(42),
        json!(true),
        json!(["a","b"]),
        json!([]),
        json!({}),
    ] {
        let package = json!({"name":name,"version":"1.0.0"});
        let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":{
            "":{"name":"root"},"local":package,"node_modules/dep":package
        }}))
        .unwrap();
        let tree = arb.load_inspection_tree(lock, None).unwrap();
        let explain = Explainer::new(&tree, tmp.path());
        for (slot, expected) in [("local", name), ("node_modules/dep", json!("dep"))] {
            let why = explain.explain(slot).unwrap();
            assert_eq!(why["name"], expected);
            assert!(why.get("errors").is_none());
            assert!(why.get("package").is_none());
        }
    }
}

// npm/cli@7acc3775 Node._explain and Edge.explain, verified with linked
// loadActual. The workspace request is absolute before overrides apply.
#[test]
fn workspace_explanation_expands_only_the_original_request() {
    use std::fs;

    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::create_dir(root.join("a")).unwrap();
    let member = json!({"name":"a","version":"1.0.0"});
    fs::write(root.join("a/package.json"), member.to_string()).unwrap();
    let raw = format!("file:{}", root.join("a").display());
    for spec in [None, Some("1.0.0"), Some("file:a"), Some("file:other")] {
        let mut project = json!({"name":"root","workspaces":["a"]});
        if let Some(value) = spec {
            project["overrides"] = json!({"a":value});
        }
        fs::write(root.join("package.json"), project.to_string()).unwrap();
        let mut tree = Arborist::new(root).load_actual_force().unwrap();
        tree.synthesize_workspace_links().unwrap();
        let edge = &tree.root().unwrap().edges_out["a"];
        let explain = Explainer::new(&tree, root);
        let via = explain.explain_via("a", &explain, edge).unwrap();
        let why = explain.explain("a").unwrap();
        for dependent in [
            &via["dependents"][0],
            &via["linksIn"][0]["dependents"][0],
            &why["linksIn"][0]["dependents"][0],
        ] {
            assert_eq!(dependent["spec"], spec.unwrap_or(&raw));
            if spec.is_some() {
                assert_eq!(dependent["rawSpec"], raw);
                assert_eq!(dependent["overridden"], true);
            } else {
                assert!(dependent.get("rawSpec").is_none());
                assert!(dependent.get("overridden").is_none());
            }
        }
        assert_eq!(edge.raw_spec, "file:a");
    }
}

// npm/cli 7acc3775 lib/node.js _explain and lib/shrinkwrap.js
// #buildLegacyLockfile both read the current provider's edgesIn.
#[test]
fn redirected_archive_requests_do_not_describe_the_old_provider() {
    let url = "https://example.org/shared.tgz";
    let mut tree = graph(json!({
        "":{"dependencies":{"a":"1","b":"1"}},
        "node_modules/a":{"version":"1.0.0","dependencies":{"shared":url}},
        "node_modules/b":{"version":"1.0.0","dependencies":{"shared":"1"}},
        "node_modules/shared":{"version":"1.0.0","resolved":url}
    }));
    let shared = "node_modules/shared";
    let nested = "node_modules/a/node_modules/shared";
    let mut owner = tree.inventory.delete("node_modules/a").unwrap();
    owner.edges_out["shared"].to = Some(nested.into());
    tree.inventory.add(owner);
    let mut local = Node::new(nested, json!({"version":"1.0.0","resolved":url})).unwrap();
    local
        .edges_in
        .push(("node_modules/a".into(), "shared".into()));
    tree.inventory.add(local);

    let explain = Explainer::new(&tree, Path::new("/project"));
    let why = explain.explain(shared).unwrap();
    assert_eq!(why["dependents"].as_array().unwrap().len(), 1);
    assert_eq!(why["dependents"][0]["from"]["name"], "b");
    for version in [1, 2] {
        let lock = tree.lockfile_with_version(Some(version)).unwrap();
        assert_eq!(lock["dependencies"]["shared"]["version"], "1.0.0");
        assert_eq!(lock["dependencies"]["shared"]["resolved"], url);
    }
}

// npm/cli 7acc3775 lib/node.js _explain retains the whole errors array.
#[test]
fn command_preserves_error_order_without_exposing_plain_messages() {
    let mut tree = graph(json!({"":{}}));
    let mut node = Node::new("node_modules/demo", json!({"name":"demo"})).unwrap();
    node.errors.push(Error::new("EINVALID", "bad node"));
    node.errors.push(Error::new("ENOENT", "missing"));
    node.errors.push(Error::new("ENOTDIR", "not a directory"));
    node.errors.push(Error::new("EACCES", "permission denied"));
    tree.inventory.add(node);
    let base = Path::new("/project");
    let explain = Explainer::new(&tree, base);
    let why = explain.command_node("node_modules/demo").unwrap();
    assert_eq!(why["errors"][0], json!({}));
    let missing = &why["errors"][1];
    assert_eq!(missing["code"], "ENOENT");
    let path = base.join("node_modules").join("demo").join("package.json");
    assert_eq!(missing["path"], json!(path));
    let codes = if cfg!(windows) {
        [-4058, -4052, -4092]
    } else {
        [-2, -20, -13]
    };
    for (i, code) in ["ENOENT", "ENOTDIR", "EACCES"].iter().enumerate() {
        assert_eq!(
            why["errors"][i + 1],
            json!({"errno":codes[i],"code":code,"syscall":"open","path":path})
        );
    }
}

// npm/cli 7acc3775 lib/arborist/load-actual.js #loadFSNode and Node._explain.
#[cfg(unix)]
#[test]
fn broken_link_manifests_report_the_target_path_for_both_nodes() {
    use std::{fs, os::unix::fs::symlink};

    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(root.join("package.json"), "{}").unwrap();
    fs::create_dir(root.join("lib")).unwrap();
    fs::create_dir(root.join("node_modules")).unwrap();
    symlink("../lib", root.join("node_modules/alias")).unwrap();
    let manifest = root.join("lib/package.json");
    for code in ["ENOENT", "EJSONPARSE"] {
        if code == "EJSONPARSE" {
            fs::write(&manifest, "{").unwrap();
        }
        let tree = Arborist::new(root).load_actual_for_query().unwrap();
        let explain = Explainer::new(&tree, root);
        for loc in ["lib", "node_modules/alias"] {
            let why = explain.command_node(loc).unwrap();
            assert_eq!(why["location"], loc);
            assert_eq!(why["errors"][0]["code"], code);
            assert_eq!(why["errors"][0]["path"], json!(manifest));
        }
    }
}

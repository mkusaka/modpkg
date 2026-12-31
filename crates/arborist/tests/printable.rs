//! Selected assertions from the actual graph snapshots in npm/cli
//! workspaces/arborist/test/{printable,node}.js. Disk inputs use temporary projects.
use modpkg_arborist::{printable::Printable, Arborist, Error, Flags, Node, Shrinkwrap, Tree};
use serde_json::{json, Value};
use std::path::Path;

const ROOT: &str = "/home/user/projects/root";

fn graph(packages: Value) -> Tree {
    let data = json!({"lockfileVersion":3,"packages":packages});
    let lock = Shrinkwrap::from_json(data).unwrap();
    Arborist::load_from_shrinkwrap(lock, None).unwrap()
}

const RESET: Flags = Flags {
    dev: true,
    optional: true,
    dev_optional: true,
    peer: true,
    extraneous: true,
};

// Directly constructed Arborist nodes begin with all flags set.
fn initial<'a>(tree: &'a Tree, base: &'a str) -> Printable<'a> {
    let mut view = Printable::new(tree, Path::new(base));
    for (location, _) in tree.inventory.iter() {
        view.set_flags(location, RESET);
    }
    view
}

fn debug(view: &Printable<'_>) -> Value {
    serde_json::from_str(&format!("{view:?}")).unwrap()
}

fn keys(map: &Value) -> Vec<&str> {
    map.as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect()
}

#[test]
fn extraneous_tree() {
    let tree = graph(json!({
        "":{"name":"printable-node","version":"1.1.1",
            "dependencies":{"prod":"1.x","b":"","missing":""}},
        "node_modules/prod":{"version":"1.2.3","dependencies":{"meta":"","b":""},
            "peerDependencies":{"peer":""},"resolved":"prod","integrity":"prod"},
        "node_modules/prod/foo":{"version":"1.2.3","dependencies":{"meta":""}},
        "node_modules/prod/bar":{"version":"1.0.0"},
        "node_modules/b":{"version":"1.2.3","resolved":"b","integrity":"b"},
        "node_modules/c":{"resolved":"c","integrity":"c"}
    }));
    let mut view = initial(&tree, ROOT);
    view.set_error("", "ERR", Some("/"));
    let plain = debug(&view);
    assert_eq!(plain["name"], "printable-node");
    assert_eq!(plain["error"], json!({"code":"ERR","path":"/"}));
    let expected = "{prod prod@1.x -> node_modules/prod}";
    assert_eq!(plain["edgesOut"]["prod"], expected);
    assert_eq!(plain["edgesOut"]["missing"], "{prod missing@* MISSING}");
    assert_eq!(keys(&plain["edgesOut"]), ["b", "missing", "prod"]);
    assert_eq!(keys(&plain["children"]), ["b", "c", "prod"]);
    let prod = &plain["children"]["prod"];
    assert_eq!(prod["resolved"], "prod");
    assert_eq!(prod["extraneous"], true);
    assert_eq!(prod["edgesOut"]["peer"], "{peer peer@* MISSING}");
    assert_eq!(prod["fsChildren"][0]["name"], "bar");
    assert_eq!(prod["fsChildren"][1]["name"], "foo");
    let incoming = &plain["children"]["b"]["edgesIn"];
    let expected = json!(["{\"\" prod b@*}", "{node_modules/prod prod b@*}"]);
    assert_eq!(incoming, &expected);
    let c = &plain["children"]["c"];
    assert!(c.get("version").is_none());
    assert!(c.get("integrity").is_none());

    view.mark_peer_conflict("", "prod");
    let report = view.render("");
    assert_eq!(report["edgesOut"]["prod"]["peerConflicted"], true);
    let child = &report["children"]["prod"];
    assert_eq!(child["edgesIn"][0]["peerConflicted"], true);
    assert_eq!(
        debug(&view)["edgesOut"]["prod"],
        "{prod prod@1.x -> node_modules/prod peerConflicted}"
    );
}

#[test]
fn variations() {
    let mut tree = graph(json!({
        // Upstream stubs a.getBundler(). Use the root as its bundler.
        "":{"name":"variations","version":"1.0.0","bundleDependencies":["a"],
            "dependencies":{"a":"^1.0.0","b":"^1.0.0"}},
        "node_modules/a":{"version":"1.1.1"},
        "node_modules/b":{"link":true,"resolved":"c"},
        "c":{"version":"1.0.0"},
        "node_modules/d":{"link":true,"resolved":"c"}
    }));
    for loc in ["node_modules/a", "node_modules/b"] {
        let mut node = tree.inventory.get(loc).unwrap().clone();
        node.errors
            .push(Error::new("ERR", "not included in output"));
        tree.inventory.add(node);
    }
    let mut view = initial(&tree, ROOT);
    view.set_error("", "ERR", None);
    let path = "/home/users/projects/root/node_modules/b";
    view.set_error_path("node_modules/b", 0, Path::new(path));
    for loc in ["", "node_modules/a"] {
        let flags = Flags {
            extraneous: false,
            ..RESET
        };
        view.set_flags(loc, flags);
    }
    view.set_flags(
        "node_modules/b",
        Flags {
            dev_optional: true,
            ..Flags::default()
        },
    );
    let out = debug(&view);
    assert_eq!(out["error"], json!({"code":"ERR"}));
    assert_eq!(out["fsChildren"][0]["name"], "c");
    let a = &out["children"]["a"];
    assert_eq!(a["errors"], json!([{"code":"ERR"}]));
    assert_eq!(a["bundled"], true);
    assert_eq!(a["dev"], true);
    assert_eq!(a["optional"], true);
    assert!(a.get("devOptional").is_none());
    let b = &out["children"]["b"];
    assert_eq!(b["packageName"], "c");
    assert_eq!(b["devOptional"], true);
    assert_eq!(b["errors"], json!([{"code":"ERR","path":path}]));
    assert_eq!(b["resolved"], "file:../c");
    assert_eq!(b["target"], json!({"location":"c"}));
    assert_eq!(out["children"]["d"]["target"], b["target"]);
}

#[test]
fn do_not_recurse_forever() {
    let tree = graph(json!({
        "":{"name":"recursive","version":"1.0.0","dependencies":{"a":"^1.0.0","b":"^1.0.0"}},
        "node_modules/a":{"version":"1.2.3"},
        "node_modules/b":{"link":true,"resolved":"b"},
        "b":{"version":"1.2.3","dependencies":{"c":""}},
        "b/node_modules/c":{"version":"1.2.3","dependencies":{"b":"9.9.9999","notfound":""}},
        "b/node_modules/c/node_modules/b":{"link":true,"resolved":"b"}
    }));
    let view = Printable::new(&tree, Path::new(ROOT));
    let out = debug(&view);
    let c = &out["fsChildren"][0]["children"]["c"];
    let nested = &c["children"]["b"];
    assert_eq!(nested["target"], json!({"location":"b"}));
    assert_eq!(nested["resolved"], "file:../../..");
    assert_eq!(nested["target"], out["children"]["b"]["target"]);
    assert_eq!(c["edgesOut"]["notfound"], "{prod notfound@* MISSING}");
    assert_eq!(
        c["edgesOut"]["b"],
        "{prod b@9.9.9999 -> b/node_modules/c/node_modules/b INVALID}"
    );
    let report = view.render("b/node_modules/c");
    assert_eq!(report["edgesOut"]["b"]["error"], "INVALID");
    assert_eq!(report["edgesOut"]["notfound"]["to"], Value::Null);
}

#[test]
fn virtual_root() {
    let tree = graph(json!({"":{"name":"baz","version":"1.2.3"}}));
    let view = initial(&tree, "/foo/bar/baz");
    let virtual_node = view.virtual_root("");
    assert_eq!(virtual_node["sourceReference"], view.render(""));
    assert_eq!(virtual_node["sourceReference"]["path"], "/foo/bar/baz");
    assert_eq!(virtual_node["path"], Value::Null);
    assert!(virtual_node.get("location").is_none());
    assert_eq!(virtual_node["isProjectRoot"], true);
    assert_eq!(virtual_node["version"], "1.2.3");
}

#[test]
fn broken_links() {
    let mut tree = graph(json!({
        "":{"name":"root"},
        "node_modules/devnull":{"link":true,"resolved":"no/thing/here"},
        "no/thing/here":{"name":"devnull"}
    }));
    tree.inventory.delete("no/thing/here").unwrap();
    let out = initial(&tree, ROOT).render("");
    let link = &out["children"]["devnull"];
    assert_eq!(link.get("target"), Some(&Value::Null));
    assert_eq!(link["resolved"], "file:../no/thing/here");
    assert_eq!(link["realpath"], format!("{ROOT}/no/thing/here"));
}

#[test]
fn show_workspaces() {
    let tree = graph(json!({
        "":{"name":"root","workspaces":["packages/*"]},
        "node_modules/a":{"link":true,"resolved":"packages/a"},
        "node_modules/b":{"link":true,"resolved":"packages/b"},
        "packages/a":{"name":"a","version":"1.2.3"},
        "packages/b":{"name":"b","version":"1.2.3"}
    }));
    let out = initial(&tree, ROOT).render("");
    let members = json!({"a":"packages/a","b":"packages/b"});
    assert_eq!(out["workspaces"], members);
    for (index, name) in ["a", "b"].into_iter().enumerate() {
        let target = format!("packages/{name}");
        let edge = &out["edgesOut"][name];
        assert_eq!(edge["type"], "workspace");
        assert_eq!(edge["spec"], format!("file:{ROOT}/{target}"));
        assert_eq!(edge["to"], format!("node_modules/{name}"));
        let link = &out["children"][name];
        assert_eq!(link["isWorkspace"], true);
        assert_eq!(link["target"], json!({"location":target}));
        assert_eq!(link["edgesIn"][0]["from"], "");
        assert_eq!(out["fsChildren"][index]["isWorkspace"], true);
        assert_eq!(out["fsChildren"][index]["location"], target);
    }
}

#[test]
fn show_bundle_info() {
    let tree = graph(json!({
        "":{"name":"root","version":"1.2.3","dependencies":{"bundler":"","a":"1","b":"2","c":"3"}},
        "node_modules/bundler":{"version":"1.2.3","bundleDependencies":["a"],"dependencies":{"a":"1"}},
        "node_modules/bundler/node_modules/a":{"version":"1.2.3","integrity":"a123"},
        "node_modules/a":{"version":"1.2.3","integrity":"a123"},
        "node_modules/c":{"version":"3.4.5","dependencies":{"a":"1"}},
        "node_modules/c/node_modules/a":{"version":"1.2.3","integrity":"a123"},
        "node_modules/b":{"version":"2.3.4","dependencies":{"a":"1","c":"2","d":"3"}},
        "node_modules/b/node_modules/a":{"version":"1.9.99"},
        "node_modules/b/node_modules/e":{"version":"2.3.4","integrity":"y"},
        "node_modules/b/node_modules/c":{"version":"2.3.4","dependencies":{"a":"2"}},
        "node_modules/b/node_modules/c/node_modules/a":{
            "version":"2.3.99","dependencies":{"e":"2"},"integrity":"a2399"
        },
        "node_modules/b/node_modules/c/node_modules/a/node_modules/e":{
            "version":"2.0.1","integrity":"x"
        },
        "node_modules/b/node_modules/d":{"version":"3.4.5","dependencies":{"a":"3"}},
        "node_modules/b/node_modules/d/node_modules/a":{"version":"3.4.5"},
        "node_modules/extraneous":{"version":"1.2.3"}
    }));
    let out = initial(&tree, "/path/to/root").render("");
    let children = &out["children"];
    let owner = &children["bundler"];
    assert_eq!(owner["bundleDependencies"], json!(["a"]));
    let a = &owner["children"]["a"];
    assert_eq!(a["bundled"], true);
    assert_eq!(a["bundler"], "node_modules/bundler");
    assert!(children["a"].get("bundled").is_none());
    assert!(children["c"]["children"]["a"].get("bundled").is_none());
    let nested = &children["b"]["children"]["c"]["children"]["a"];
    assert_eq!(nested["children"]["e"]["version"], "2.0.1");
    let child = &nested["children"]["e"];
    assert_eq!(nested["edgesOut"]["e"]["to"], child["location"]);
    assert_eq!(children["extraneous"]["extraneous"], true);
}

#[test]
fn show_overrides() {
    let mut tree = graph(json!({
        "":{"name":"root","version":"1.0.0","dependencies":{"foo":"^1.0.0"},
            "overrides":{"bar":"2.0.0"}},
        "node_modules/foo":{"version":"1.0.0","dependencies":{"bar":"^1.0.0"}},
        "node_modules/bar":{"version":"2.0.0"}
    }));
    let mut root = tree.root().unwrap().clone();
    root.name = "path".into();
    tree.inventory.add(root);
    let path = Path::new("/some/path");
    let out = tree.printable(path);
    assert_eq!(out["name"], "path");
    assert_eq!(out["packageName"], "root");
    for node in [&out, &out["children"]["foo"], &out["children"]["bar"]] {
        assert_eq!(node["overrides"], json!({"bar":"2.0.0"}));
    }
    let edge = &out["children"]["foo"]["edgesOut"]["bar"];
    assert_eq!(edge["spec"], "^1.0.0");
    assert_eq!(edge["override"], "2.0.0");
    let compact = debug(&Printable::new(&tree, path));
    assert_eq!(
        compact["children"]["foo"]["edgesOut"]["bar"],
        "{prod bar@^1.0.0 overridden:2.0.0 -> node_modules/bar}"
    );
    assert_eq!(
        compact["children"]["bar"]["edgesIn"][0],
        "{node_modules/foo prod bar@^1.0.0}"
    );
}

#[test]
fn virtual_source_retains_root_dev_edges() {
    let tree = graph(json!({"":{"name":"project","devDependencies":{"a":"1"}}}));
    let view = Printable::new(&tree, Path::new("/some/project/path"));
    let virtual_node = view.virtual_root("");
    assert_eq!(virtual_node["edgesOut"]["a"]["type"], "dev");
}

#[test]
fn lone_root_with_overrides() {
    // test/node.js:43. The root is the only inventory record and owns
    // its override rule even before any descendant refers to the rule.
    let tree = graph(json!({"":{"name":"root","overrides":{"foo":"1"}}}));
    let root = tree.root().unwrap();
    assert_eq!(tree.inventory.iter().len(), 1);
    assert!(tree.inventory.has(root));
    assert!(root.target.is_none());
    assert!(root.errors.is_empty());
    assert!(!root.inert());
    assert!(root.edges_in.is_empty());
    assert!(root.edges_out.is_empty());
    assert_eq!(
        initial(&tree, ROOT).render(""),
        json!({
            "name":"root","location":"","path":ROOT,"isProjectRoot":true,
            "dev":true,"peer":true,"optional":true,"extraneous":true,
            "overrides":{"foo":"1"}
        })
    );
}

// npm/cli 7acc3775 lib/printable.js ArboristNode and test/link.js
// "link gets version from target", extended to an edited package name.
#[test]
fn printable_links_keep_the_assigned_name_and_follow_the_live_version() {
    let mut tree = graph(json!({
        "":{},
        "packages/a":{"name":"a","version":"1.0.0"},
        "node_modules/a":{"link":true,"resolved":"packages/a"},
        "node_modules/alias":{"link":true,"resolved":"packages/a"}
    }));
    let edited = json!({"name":"new","version":"2.0.0"});
    tree.inventory.add(Node::new("packages/a", edited).unwrap());
    tree.reload_edges().unwrap();
    let view = Printable::new(&tree, Path::new(ROOT));
    let direct = view.render("node_modules/a");
    let alias = view.render("node_modules/alias");
    assert!(direct.get("packageName").is_none());
    assert_eq!(alias["packageName"], "a");
    for link in [direct, alias] {
        assert_eq!(link["version"], "2.0.0");
        assert_eq!(link["target"]["packageName"], "new");
    }
}

// npm/cli 7acc3775 test/link.js "link resolved is relpath to realpath"
// and lib/relpath.js, using Node's native path.relative case rules.
#[test]
fn printable_and_attached_links_use_the_same_native_relative_path() {
    let tree = graph(json!({
        "":{},
        "Apps/node_modules/alias":{"link":true,"resolved":"apps/real"},
        "apps/real":{"name":"real","version":"1.0.0"}
    }));
    let path = "Apps/node_modules/alias";
    let expected = if cfg!(windows) {
        "file:../real"
    } else {
        "file:../../apps/real"
    };
    let resolved = tree.link(path).unwrap().resolved();
    assert_eq!(resolved.as_deref(), Some(expected));
    let view = Printable::new(&tree, Path::new(ROOT));
    assert_eq!(view.render(path)["resolved"], expected);
}

// npm/cli 7acc3775 test/printable.js "variations" and lib/node.js
// getBundler. A lockfile's inBundle value is not a live declaration.
#[test]
fn printable_uses_the_current_bundle_owner_over_cached_metadata() {
    for declared in [false, true] {
        for cached in [false, true] {
            let bundles = if declared { json!(["a"]) } else { json!([]) };
            let tree = graph(json!({
                "":{"name":"r","dependencies":{"a":"1"},"bundleDependencies":bundles},
                "node_modules/a":{"version":"1.0.0","inBundle":cached}
            }));
            let out = Printable::new(&tree, Path::new(ROOT)).render("node_modules/a");
            assert_eq!(out.get("bundled").is_some(), declared);
            assert!(out.get("bundler").is_none());
        }
    }
}

// npm/cli 7acc3775 test/printable.js "variations" and lib/node.js
// packageName/version getters keep truthy values without coercion.
#[test]
fn printable_keeps_raw_identity_fields_including_the_live_link_version() {
    let mut tree = graph(json!({
        "":{},
        "node_modules/alias":{"link":true,"resolved":"lib"},
        "lib":{"name":"original","version":"1.0.0"}
    }));
    for value in [json!(["lib"]), json!(true), json!(7), json!({})] {
        let package = json!({"name":value,"version":value});
        tree.inventory.add(Node::new("lib", package).unwrap());
        let link = Printable::new(&tree, Path::new(ROOT)).render("node_modules/alias");
        assert_eq!(link["packageName"], "original");
        assert_eq!(link["version"], value);
        assert_eq!(link["target"]["packageName"], value);
        assert_eq!(link["target"]["version"], value);
    }
    for value in [json!(0), json!(false), json!("")] {
        let package = json!({"name":value,"version":value});
        tree.inventory.add(Node::new("lib", package).unwrap());
        let link = Printable::new(&tree, Path::new(ROOT)).render("node_modules/alias");
        assert!(link.get("version").is_none());
        assert!(link["target"].get("version").is_none());
        assert!(link["target"].get("packageName").is_none());
    }
}

// npm/cli 7acc3775 lib/printable.js EdgeIn/EdgeOut and test/node.js
// "reloading named edges should refresh edgesIn".
#[test]
fn printable_edges_follow_detached_and_redirected_requests() {
    let mut tree = graph(json!({
        "":{"dependencies":{"a":"1"},"optionalDependencies":{"extra":"1"}},
        "node_modules/a":{"version":"1.0.0","dependencies":{"extra":"1"}},
        "node_modules/extra":{"version":"1.0.0"}
    }));
    let mut a = tree.inventory.delete("node_modules/a").unwrap();
    a.edges_out["extra"].to = None;
    tree.inventory.add(a);
    let initial = tree.printable(Path::new(ROOT));
    let extra = &initial["children"]["extra"];
    assert_eq!(extra["edgesIn"].as_array().unwrap().len(), 1);
    assert_eq!(extra["edgesIn"][0]["from"], "");

    tree.inventory.delete("node_modules/extra").unwrap();
    tree.inventory.delete("node_modules/a").unwrap();
    let view = Printable::new(&tree, Path::new(ROOT));
    let out = view.render("");
    assert_eq!(out["edgesOut"]["a"]["error"], "MISSING");
    assert_eq!(out["edgesOut"]["a"]["to"], Value::Null);
    assert_eq!(out["edgesOut"]["extra"]["to"], Value::Null);
    assert!(out["edgesOut"]["extra"].get("error").is_none());
    assert_eq!(debug(&view)["edgesOut"]["a"], "{prod a@1 MISSING}");
}

// npm/cli 7acc3775 lib/node.js nameFromFolder and lib/printable.js
// ArboristNode. The view can supply a base for a pathless lock graph.
#[test]
fn printable_uses_the_scoped_base_and_clamps_external_paths_at_the_root() {
    let mut tree = graph(json!({"":{}}));
    tree.inventory
        .add(Node::new("../../../lib", json!({})).unwrap());
    let view = Printable::new(&tree, Path::new("/@scope/pkg"));
    let root = view.render("");
    assert_eq!(root["name"], "@scope/pkg");
    assert!(root.get("packageName").is_none());
    assert_eq!(view.render("../../../lib")["path"], "/lib");
    let relative = Printable::new(&tree, Path::new("../pkg"));
    assert_eq!(relative.render("../../../lib")["path"], "../../../lib");
}

// npm/cli 7acc3775 lib/printable.js ArboristNode uses tree.resolved
// after lib/arborist/load-virtual.js #loadNode normalizes the source.
#[test]
fn printable_uses_the_lock_directory_for_virtual_resolutions() {
    use std::fs;

    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().canonicalize().unwrap();
    let root = Path::new(base.to_str().unwrap().trim_start_matches(r"\\?\"));
    let manifest = json!({"name":"app","dependencies":{"a":"1","b":"1"}});
    let lock = json!({"lockfileVersion":3,"packages":{
        "":manifest,
        "node_modules/a":{"version":"1.0.0","resolved":"./vendor/a.tgz"},
        "node_modules/b":{"version":"1.0.0","resolved":"github:a/b#main"}
    }});
    fs::write(root.join("package.json"), manifest.to_string()).unwrap();
    fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
    let arb = Arborist::new(root);
    let disk = arb.load_virtual().unwrap();
    let mut supplied = graph(json!({"":manifest}));
    let metadata = Shrinkwrap::from_json(lock).unwrap();
    arb.load_virtual_into(&mut supplied, Some(metadata)).unwrap();
    let archive = format!("file:{}", root.join("vendor").join("a.tgz").display());
    for tree in [disk, supplied] {
        let view = tree.printable(Path::new(ROOT));
        assert_eq!(view["children"]["a"]["resolved"], archive);
        assert_eq!(
            view["children"]["b"]["resolved"],
            "git+ssh://git@github.com/a/b.git#main"
        );
    }
    assert!(!root.join("vendor").exists());
}

// npm/cli 7acc3775 lib/printable.js ArboristNode reads the flags chosen
// by load-virtual.js #checkRootEdges, including a standalone devOptional.
#[test]
fn printable_keeps_virtual_flags_until_a_root_request_changes() {
    use std::fs;

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let mut pkg = json!({"name":"app","dependencies":{"a":"1","b":"1"}});
    let lock = json!({"lockfileVersion":3,"packages":{
        "":pkg,
        "node_modules/a":{"version":"1.0.0","devOptional":true,"peer":true},
        "node_modules/b":{"version":"1.0.0","dev":true,"optional":true}
    }});
    fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
    for edited in [false, true] {
        if edited {
            pkg["dependencies"]["b"] = json!("^1");
        }
        fs::write(root.join("package.json"), pkg.to_string()).unwrap();
        let tree = Arborist::new(root).load_virtual().unwrap();
        let out = tree.printable(root);
        let a = &out["children"]["a"];
        let b = &out["children"]["b"];
        assert_eq!(a.get("devOptional").is_none(), edited);
        assert_eq!(a.get("peer").is_none(), edited);
        assert_eq!(b.get("dev").is_none(), edited);
        assert_eq!(b.get("optional").is_none(), edited);
        assert!(b.get("devOptional").is_none());
    }
}

// npm/cli 7acc3775 lib/printable.js treeError after #loadFSNode sets
// EJSONPARSE.path. A caller-provided path can replace the default.
#[test]
fn printable_reports_the_manifest_path_for_parse_errors() {
    use std::fs;

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let slot = "node_modules/bad";
    fs::write(root.join("package.json"), "{}").unwrap();
    fs::create_dir_all(root.join(slot)).unwrap();
    fs::write(root.join(slot).join("package.json"), "{").unwrap();
    let tree = Arborist::new(root).load_actual_for_query().unwrap();
    let mut view = Printable::new(&tree, Path::new(ROOT));
    let path = format!("{ROOT}/{slot}/package.json");
    assert_eq!(
        view.render(slot)["errors"],
        json!([{"code":"EJSONPARSE","path":path}])
    );
    view.set_error_path(slot, 0, Path::new("custom.json"));
    assert_eq!(view.render(slot)["errors"][0]["path"], "custom.json");
}

// npm/cli 7acc3775 lib/printable.js EdgeIn/EdgeOut and lib/dep-valid.js
// tarballValid use the same archive identity for both sides of an edge.
#[test]
fn printable_compares_local_tarballs_relative_to_the_project() {
    let dir = tempfile::tempdir().unwrap();
    let cases = [("file:./vendor/a.tgz", false), ("file:other/a.tgz", true)];
    for (file, invalid) in cases {
        let tree = graph(json!({
            "":{"name":"app","dependencies":{"a":"file:vendor/a.tgz"}},
            "node_modules/a":{"version":"1.0.0","resolved":file}
        }));
        let report = tree.printable(dir.path());
        let outgoing = &report["edgesOut"]["a"];
        let incoming = &report["children"]["a"]["edgesIn"][0];
        for edge in [outgoing, incoming] {
            assert_eq!(edge["spec"], "file:vendor/a.tgz");
            assert_eq!(edge["error"] == "INVALID", invalid);
        }
    }
    assert!(!dir.path().join("vendor").exists());
}

// npm/cli 7acc3775 lib/node.js constructor falls back to _resolved
// when no modern pin is supplied, except for obsolete local paths.
#[test]
fn printable_falls_back_to_legacy_resolutions_without_restoring_stale_files() {
    use std::fs;

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let url = "https://example.test/pinned.tgz";
    let packages = json!({
        "":{"name":"app"},
        "node_modules/a":{"version":"1.0.0","_resolved":"github:a/b#main"},
        "node_modules/b":{"version":"1.0.0","_resolved":"file:old.tgz","_where":"old"},
        "node_modules/c":{"version":"1.0.0","resolved":url,"_resolved":"github:a/b#main"}
    });
    let lock = json!({"lockfileVersion":3,"packages":packages});
    fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
    fs::write(root.join("package.json"), packages[""].to_string()).unwrap();
    let virtual_tree = Arborist::new(root).load_virtual().unwrap();
    for tree in [graph(packages), virtual_tree] {
        let view = tree.printable(root);
        let children = &view["children"];
        let git = "git+ssh://git@github.com/a/b.git#main";
        assert_eq!(children["a"]["resolved"], git);
        assert!(children["b"].get("resolved").is_none());
        assert_eq!(children["c"]["resolved"], url);
    }
}

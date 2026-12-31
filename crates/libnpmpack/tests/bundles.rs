//! Port of the bundle override cases in workspaces/libnpmpack/test/index.js.
use modpkg_libnpmpack::{Options, Package};
use serde_json::{Value, json};
use std::{fs, path::Path};

fn write(root: &Path, path: &str, pkg: Value) {
    let dir = root.join(path);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("package.json"), pkg.to_string()).unwrap();
}

fn pack(root: &Path, mut pkg: Value) -> std::io::Result<Value> {
    pkg["name"] = "my-cool-pkg".into();
    pkg["version"] = "1.0.0".into();
    write(root, "", pkg);
    Package::load(root)?.pack(&Options {
        destination: root.to_owned(),
        workspace_prefix: None,
        global_ignore_file: None,
        dry_run: true,
        ignore_scripts: false,
        foreground: false,
    })
}

#[test]
fn affected_bundles_fail_before_prepack() {
    for (key, multiple) in [
        ("bundledDependencies", false),
        ("bundledDependencies", true),
        ("bundleDependencies", false),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let mut pkg = json!({
            (key):["foo"],
            "dependencies":{"foo":"1.0.0"},
            "overrides":{"bar":"2.0.0"},
            "scripts":{"prepack":"echo prepack > hook"}
        });
        let mut foo = json!({"name":"foo","version":"1.0.0","dependencies":{"bar":"^1.0.0"}});
        if multiple {
            pkg["overrides"]["baz"] = "3.0.0".into();
            foo["dependencies"]["baz"] = "^1.0.0".into();
            write(
                root,
                "node_modules/foo/node_modules/baz",
                json!({"name":"baz","version":"3.0.0"}),
            );
        }
        write(root, "node_modules/foo", foo);
        write(
            root,
            "node_modules/foo/node_modules/bar",
            json!({"name":"bar","version":"2.0.0"}),
        );
        let err = pack(root, pkg).unwrap_err().to_string();
        let message = if multiple {
            "affect bundled packages (bar, baz)"
        } else {
            "affects a bundled package (bar)"
        };
        assert!(
            err.starts_with("EBUNDLEOVERRIDE:") && err.contains(message),
            "{err}"
        );
        assert!(!root.join("hook").exists());
    }
}

// npm/cli 7acc3775 workspaces/libnpmpack/test/index.js "refuses to pack
// when overrides affect a bundled package", extended to Node.overridden.
#[test]
fn bundle_overrides_follow_installed_versions_and_not_spec_differences() {
    for (name, rule, expected) in [
        ("foo", "1.0.0", true),
        ("bar", "2.0.0", true),
        ("bar", "^2.0.0", false),
        ("bar", "3.0.0", false),
        ("bar@^2", "2.0.0", true),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        write(
            root,
            "node_modules/foo",
            json!({"name":"foo","version":"1.0.0","dependencies":{"bar":"2.0.0"}}),
        );
        write(
            root,
            "node_modules/foo/node_modules/bar",
            json!({"name":"bar","version":"2.0.0"}),
        );
        let pkg = json!({
            "bundleDependencies":["foo"],
            "dependencies":{"foo":"1.0.0"},
            "overrides":{(name):rule}
        });
        let result = pack(root, pkg);
        if expected {
            let package = name.split('@').next().unwrap();
            let error = result.unwrap_err().to_string();
            assert!(error.starts_with("EBUNDLEOVERRIDE:"), "{error}");
            assert!(error.contains(&format!("affects a bundled package ({package})")));
        } else {
            assert_eq!(result.unwrap()["bundled"], json!(["foo"]));
        }
    }
}

// npm/cli 7acc3775 workspaces/libnpmpack/lib/index.js scans inventory
// for root-bundled nodes, including peers deduped to the root.
#[test]
fn overrides_follow_root_bundle_ownership_before_prepack() {
    for peer in [true, false] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let pkg = json!({
            "bundleDependencies":["foo"],
            "dependencies":{"foo":"1.0.0"},
            "devDependencies":{"out":"1.0.0"},
            "overrides":{"bar":"2.0.0"}
        });
        let mut foo = json!({"name":"foo","version":"1.0.0"});
        let bar = json!({"name":"bar","version":"2.0.0"});
        if peer {
            foo["peerDependencies"] = json!({"bar":"^1.0.0"});
            write(root, "node_modules/bar", bar);
        } else {
            let out = json!({
                "name":"out","version":"1.0.0",
                "bundleDependencies":["bar"],"dependencies":{"bar":"^1.0.0"}
            });
            write(root, "node_modules/out", out);
            write(root, "node_modules/out/node_modules/bar", bar);
        }
        write(root, "node_modules/foo", foo);
        let result = pack(root, pkg);
        if peer {
            let err = result.unwrap_err().to_string();
            assert!(err.starts_with("EBUNDLEOVERRIDE:"), "{err}");
            assert!(err.contains("affects a bundled package (bar)"));
        } else {
            assert_eq!(result.unwrap()["bundled"], json!(["foo"]));
        }
    }
}

#[test]
fn unrelated_overrides_are_allowed() {
    for (bundled, outside, transitive, dev) in [
        ("keep", "dev", "transdev", true),
        ("foo", "qux", "baz", false),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let mut pkg = json!({"bundledDependencies":[bundled],"dependencies":{(bundled):"1.0.0"},"overrides":{(transitive):"2.0.0"}});
        if dev {
            pkg["devDependencies"] = json!({(outside):"1.0.0"})
        } else {
            pkg["dependencies"][outside] = "^1.0.0".into()
        }
        write(
            root,
            &format!("node_modules/{bundled}"),
            json!({"name":bundled,"version":"1.0.0"}),
        );
        write(
            root,
            &format!("node_modules/{outside}"),
            json!({"name":outside,"version":"1.0.0","dependencies":{(transitive):"^1.0.0"}}),
        );
        write(
            root,
            &format!("node_modules/{outside}/node_modules/{transitive}"),
            json!({"name":transitive,"version":"2.0.0"}),
        );
        let result = pack(root, pkg).unwrap();
        assert_eq!(result["bundled"], json!([bundled]));
        assert_eq!(result["entryCount"], 2);
    }
}

#[test]
fn either_field_alone_is_allowed() {
    for pkg in [
        json!({"bundledDependencies":[]}),
        json!({"overrides":{"lru-cache":"6.0.0"}}),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        assert_eq!(pack(tmp.path(), pkg).unwrap()["entryCount"], 1);
    }
}

#[cfg(unix)]
#[test]
fn direct_bundle_keeps_logical_paths_and_rejects_mismatched_manifests() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("app");
    let pkg =
        json!({"dependencies":{"@scope/history":"1"},"bundleDependencies":["@scope/history"]});
    fs::create_dir_all(root.join("node_modules/@scope")).unwrap();
    let link = root.join("node_modules/@scope/history");
    std::os::unix::fs::symlink("../../../history", link).unwrap();
    write(
        tmp.path(),
        "history",
        json!({"name":"@scope/history","version":"1.0.0","files":["index.js"]}),
    );
    fs::write(tmp.path().join("history/index.js"), "module.exports = 1").unwrap();
    let archive = pack(&root, pkg.clone()).unwrap();
    assert_eq!(archive["bundled"], json!(["@scope/history"]));
    assert_eq!(archive["entryCount"], 3);
    assert!(
        archive["files"]
            .as_array()
            .unwrap()
            .iter()
            .any(
                |item| item["path"] == "node_modules/@scope/history/index.js" && item["size"] == 18
            )
    );
    write(
        tmp.path(),
        "history",
        json!({"name":"different","version":"1.0.0"}),
    );
    assert!(pack(&root, pkg).is_err());
}

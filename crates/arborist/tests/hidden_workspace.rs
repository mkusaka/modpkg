//! npm ci refreshes linked workspace script metadata only in its installation cache.
use modpkg_arborist::{Arborist, ReifyOptions};
use serde_json::{json, Value};
use std::fs;

#[test]
fn ci_reads_current_workspace_install_hooks_even_when_scripts_are_disabled() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let pkg = json!({"name":"project","workspaces":["packages/*"]});
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    let mut lock = json!({"lockfileVersion":3,"packages":{"":pkg}});
    let cases = [
        (
            "added-pre",
            json!({"preinstall":"node --version"}),
            false,
            true,
        ),
        (
            "added-install",
            json!({"install":"node --version"}),
            false,
            true,
        ),
        (
            "added-post",
            json!({"postinstall":"node --version"}),
            false,
            true,
        ),
        ("removed", json!({}), true, false),
        (
            "prepare-only",
            json!({"prepare":"node --version"}),
            true,
            false,
        ),
        ("empty", json!({"install":""}), false, false),
        ("explicit", json!({}), false, true),
    ];
    for (name, scripts, locked, _) in &cases {
        let path = format!("packages/{name}");
        let mut manifest = json!({"name":name,"version":"1.0.0","license":"ISC"});
        lock["packages"][&path] = manifest.clone();
        if *locked {
            lock["packages"][&path]["hasInstallScript"] = json!(true);
        }
        lock["packages"][format!("node_modules/{name}")] = json!({"resolved":path,"link":true});
        manifest["scripts"] = scripts.clone();
        if *name == "explicit" {
            manifest["hasInstallScript"] = json!(true);
        }
        fs::create_dir_all(root.join(&path)).unwrap();
        fs::write(root.join(&path).join("package.json"), manifest.to_string()).unwrap();
    }
    let bytes = lock.to_string();
    fs::write(root.join("package-lock.json"), &bytes).unwrap();
    Arborist::new(root)
        .reify_with_options(
            ReifyOptions {
                ignore_scripts: true,
                ..Default::default()
            },
            |_, _| panic!("workspace links need no archive"),
        )
        .unwrap();
    let hidden: Value =
        serde_json::from_slice(&fs::read(root.join("node_modules/.package-lock.json")).unwrap())
            .unwrap();
    for (name, _, _, expected) in cases {
        let mut meta = json!({"version":"1.0.0","license":"ISC"});
        if expected {
            meta["hasInstallScript"] = json!(true);
        }
        assert_eq!(
            hidden["packages"][format!("packages/{name}")],
            meta,
            "{name}"
        );
    }
    assert_eq!(
        fs::read_to_string(root.join("package-lock.json")).unwrap(),
        bytes
    );
}

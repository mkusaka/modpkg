//! Port of npm/cli workspaces/arborist/test/arborist/reify.js.
//! Reify platform-specifying-test-package from deterministic local metadata.
use modpkg_arborist::{arborist::EnginePolicy, Arborist, ReifyOptions};
use modpkg_npm_install_checks::Environment;
use serde_json::json;
use std::fs;

const PLATFORM: Environment<'static> = Environment {
    os: "not-your-os",
    cpu: "not-your-cpu",
    libc: Some("not-your-libc"),
};

fn optional(platform: Option<Environment<'_>>, force: bool, expected: bool) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let arb = Arborist::new(root);
    let pkg = json!({"name":"platform-test","version":"1.0.0","optionalDependencies":{"platform-specifying-test-package":"1.0.0"}});
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    let node = "node_modules/platform-specifying-test-package";
    let tree=Arborist::build_ideal_tree(pkg,|edge|Ok(json!({
        "name":edge.name,"version":"1.0.0","resolved":"https://registry.example/fixture","integrity":"sha512-fixture",
        "os":[PLATFORM.os],"cpu":[PLATFORM.cpu],"libc":[PLATFORM.libc]
    }))).unwrap();
    let lock = tree.lockfile_v3().unwrap();
    fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
    let options = ReifyOptions {
        platform,
        dependency_engines: Some(EnginePolicy {
            force,
            strict: false,
            node_version: || None,
            npm_version: "12.2.3",
            warn: None,
        }),
        ..Default::default()
    };
    assert_eq!(tree.inert(options).unwrap().contains(node), !expected);
    let mut extracted = 0;
    let installed = arb
        .reify_tree(tree, options, |pkg, path| {
            extracted += 1;
            fs::write(path.join("package.json"), pkg.package.to_string()).unwrap();
            Ok(())
        })
        .unwrap();
    assert_eq!(installed.inventory.get(node).is_some(), expected);
    assert_eq!(root.join(node).join("package.json").is_file(), expected);
    assert_eq!(extracted, usize::from(expected));
    assert_eq!(
        fs::read_to_string(root.join("package-lock.json")).unwrap(),
        lock.to_string()
    );
}

#[test]
fn skipped_optional_is_not_installed() {
    optional(None, false, false);
}
#[test]
fn force_cannot_install_incompatible_optional() {
    optional(None, true, false);
}
#[test]
fn matched_target_platform() {
    optional(Some(PLATFORM), false, true);
}
#[test]
fn target_cpu_mismatch() {
    optional(
        Some(Environment {
            cpu: "another-cpu",
            ..PLATFORM
        }),
        false,
        false,
    );
}
#[test]
fn target_os_mismatch() {
    optional(
        Some(Environment {
            os: "another-os",
            ..PLATFORM
        }),
        false,
        false,
    );
}
#[test]
fn target_libc_mismatch() {
    // The upstream fixture repeats the OS mismatch. Exercise both the
    // original input and the libc-only mismatch described by its title.
    optional(
        Some(Environment {
            os: "another-os",
            ..PLATFORM
        }),
        false,
        false,
    );
    optional(
        Some(Environment {
            libc: Some("another-libc"),
            ..PLATFORM
        }),
        false,
        false,
    );
}

//! npm/cli workspaces/arborist/test/arborist/rebuild.js:1347.
use modpkg_arborist::{Arborist, ReifyOptions};
use serde_json::json;
use std::fs;

fn strict() -> ReifyOptions<'static> {
    ReifyOptions {
        strict_allow_scripts: true,
        ..Default::default()
    }
}

fn fixture(nested: bool) -> tempfile::TempDir {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let project = root.join("project");
    let modules = root.join("global/node_modules");
    fs::create_dir_all(&project).unwrap();
    fs::create_dir_all(&modules).unwrap();
    let mut pkg = json!({
        "name":"owner","version":"1.0.0","scripts":{"postinstall":"echo ran > ran"}
    });
    if nested {
        pkg["dependencies"] = json!({"dep":"1"});
        let dir = project.join("node_modules/dep");
        fs::create_dir_all(&dir).unwrap();
        let dep = json!({
            "name":"dep","version":"1.0.0","scripts":{"install":"echo ran > ran"}
        });
        fs::write(dir.join("package.json"), dep.to_string()).unwrap();
    }
    fs::write(project.join("package.json"), pkg.to_string()).unwrap();
    let link = modules.join("owner");
    #[cfg(unix)]
    std::os::unix::fs::symlink("../../project", link).unwrap();
    #[cfg(windows)]
    std::os::windows::fs::symlink_dir(&project, link).unwrap();
    tmp
}

#[test]
fn owner_exemption_is_exact() {
    for nested in [false, true] {
        let tmp = fixture(nested);
        let owner = tmp.path().join("project").canonicalize().unwrap();
        let arb = Arborist::new(tmp.path().join("global")).with_global_scripts();
        let owners = std::slice::from_ref(&owner);
        let result = arb.rebuild_global_with_owner_paths(strict(), owners);
        if nested {
            let err = result.unwrap_err();
            assert_eq!(err.code, "ESTRICTALLOWSCRIPTS");
            assert!(err.message.contains("node_modules/dep"));
            assert!(!owner.join("node_modules/dep/ran").exists());
        } else {
            let report = result.unwrap();
            assert!(report.unreviewed.is_empty());
            assert!(report.scripts_run.is_empty());
        }
        assert!(!owner.join("ran").exists());
    }
}

#[test]
fn wrong_owner_and_empty_lists_do_not_exempt_links() {
    let tmp = fixture(false);
    let root = tmp.path().canonicalize().unwrap();
    let arb = Arborist::new(root.join("global")).with_global_scripts();
    for paths in [vec![], vec![root.join("wrong")], vec![root.clone()]] {
        let err = arb.rebuild_global_with_owner_paths(strict(), &paths);
        assert_eq!(err.unwrap_err().code, "EINVALIDLOCATION");
    }
    assert!(!root.join("project/ran").exists());
}

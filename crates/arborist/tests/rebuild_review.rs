//! npm/cli workspaces/arborist/test/arborist/rebuild.js:972-1000.
//! A separate strictAllowScriptsPolicy checks review, never permission.
use modpkg_arborist::{Arborist, ReifyOptions};
use serde_json::json;
use std::fs;

fn project() -> tempfile::TempDir {
    let temp = tempfile::tempdir().unwrap();
    let dep = temp.path().join("node_modules/dep");
    fs::create_dir_all(&dep).unwrap();
    let root = json!({"name":"project","dependencies":{"dep":"*"}});
    fs::write(temp.path().join("package.json"), root.to_string()).unwrap();
    let pkg = json!({
        "name":"dep","version":"1.0.0","scripts":{"install":"echo installed > marker"}
    });
    fs::write(dep.join("package.json"), pkg.to_string()).unwrap();
    temp
}

fn strict() -> ReifyOptions<'static> {
    ReifyOptions {
        strict_allow_scripts: true,
        ..Default::default()
    }
}

#[test]
fn review_does_not_grant_execution() {
    for reviewed in [true, false] {
        let temp = project();
        let policy = if reviewed {
            json!({"dep":true})
        } else {
            json!({})
        };
        let arb = Arborist::new(temp.path()).with_strict_script_review_policy(policy);
        let result = arb.rebuild(strict(), &[]);
        if reviewed {
            let report = result.unwrap();
            assert!(report.scripts_run.is_empty());
            assert!(report.unreviewed.is_empty());
        } else {
            assert_eq!(result.unwrap_err().code, "ESTRICTALLOWSCRIPTS");
        }
        assert!(!temp.path().join("node_modules/dep/marker").exists());
        let report = arb.rebuild(Default::default(), &[]).unwrap();
        assert!(report.scripts_run.is_empty());
        assert_eq!(report.unreviewed, ["node_modules/dep"]);
    }
}

#[test]
fn strict_review_precedes_the_normal_execution_gate() {
    let temp = project();
    let root = temp.path();
    let lock = json!({"lockfileVersion":3,"packages":{
        "":{"name":"project","dependencies":{"dep":"*"}},
        "node_modules/dep":{
            "version":"1.0.0",
            "resolved":"https://registry.npmjs.org/dep/-/dep-1.0.0.tgz",
            "integrity":"sha256-47DEQpj8HBSa+/TImW+5JCeuQeRkm5NMpJWZG3hSuFU="
        }
    }});
    fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
    let arb = Arborist::new(root)
        .with_script_policy(json!({"dep":true}))
        .with_strict_script_review_policy(json!({}));
    let err = arb.rebuild(strict(), &[]).unwrap_err();
    assert_eq!(err.code, "ESTRICTALLOWSCRIPTS");
    let marker = root.join("node_modules/dep/marker");
    assert!(!marker.exists());

    // A review decision resolves the strict check. The independent
    // execution policy still decides whether this authenticated source runs.
    let arb = arb.with_strict_script_review_policy(json!({"dep":false}));
    let report = arb.rebuild(strict(), &[]).unwrap();
    assert_eq!(report.scripts_run.len(), 1);
    assert!(marker.is_file());
}

// npm/cli workspaces/arborist/test/arborist/rebuild.js:953.
#[test]
fn denied_missing_manifest_preserves_native_detection() {
    for strict_allow_scripts in [false, true] {
        let temp = project();
        let dir = temp.path().join("node_modules/dep");
        fs::remove_file(dir.join("package.json")).unwrap();
        fs::write(dir.join("binding.gyp"), "{}").unwrap();
        let arb = Arborist::new(temp.path()).with_script_policy(json!({"dep":false}));
        let tree = arb.load_actual().unwrap();
        let options = ReifyOptions {
            strict_allow_scripts,
            ..Default::default()
        };
        let report = arb.rebuild(options, &[]).unwrap();
        assert!(report.scripts_run.is_empty());
        let node = tree.inventory.get("node_modules/dep").unwrap();
        let run = modpkg_run_script::RunOptions::new(&dir, "install");
        let inferred = modpkg_run_script::script_command(&run, &node.package);
        assert_eq!(inferred, Some("node-gyp rebuild"));
    }
}

#[test]
fn missing_or_malformed_metadata_cannot_authorize_a_build() {
    let temp = project();
    let dir = temp.path().join("node_modules/dep");
    let manifest = dir.join("package.json");
    fs::remove_file(&manifest).unwrap();
    let denied = Arborist::new(temp.path()).with_script_policy(json!({"dep":false}));
    let err = denied.rebuild(strict(), &[]).unwrap_err();
    assert_eq!(err.code, "ENOENT");
    fs::write(dir.join("binding.gyp"), "{}").unwrap();
    for policy in [json!({}), json!({"dep":true})] {
        let arb = Arborist::new(temp.path()).with_script_policy(policy);
        assert_eq!(arb.rebuild(strict(), &[]).unwrap_err().code, "ENOENT");
    }
    fs::write(&manifest, "{").unwrap();
    let err = denied.rebuild(strict(), &[]).unwrap_err();
    assert_eq!(err.code, "EJSONPARSE");
}

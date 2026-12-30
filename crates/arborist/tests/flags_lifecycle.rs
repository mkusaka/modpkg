//! Reduced fixture from npm/cli workspaces/arborist/test/arborist/rebuild.js,
//! "verify dep flags in script environments". No external package code runs.
use modpkg_arborist::{Arborist, ReifyOptions};
use serde_json::json;
use std::fs;

#[test]
fn script_environment_distinguishes_shared_from_nested_optional_dependencies() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let mut pkg = json!({
        "name":"testing-rebuild-script-env-flags",
        "devDependencies":{"devdep":"1.0.0"},
        "optionalDependencies":{"optdep":"1.0.0"},
        "allowScripts":{}
    });
    let expected = [
        ("devdep", "npm_package_dev"),
        ("optdep", "npm_package_optional"),
        ("opt-and-dev", "npm_package_dev\nnpm_package_optional"),
        ("devopt", "npm_package_dev_optional"),
    ];
    let mut lock = json!({"lockfileVersion":3,"requires":true,"packages":{}});
    fs::write(
        root.join("env.js"),
        r#"
const flags = ['dev','optional','dev_optional','peer'].map(f => 'npm_package_' + f)
require('node:fs').writeFileSync('env', flags.filter(f => process.env[f]).join('\n'))
"#,
    )
    .unwrap();
    for (name, _) in expected {
        pkg["allowScripts"][name] = json!(true);
        let location = format!("node_modules/{name}");
        let dir = root.join(&location);
        fs::create_dir_all(&dir).unwrap();
        let mut dep =
            json!({"name":name,"version":"1.0.0","scripts":{"postinstall":"node ../../env.js"}});
        if name == "devdep" || name == "optdep" {
            dep["dependencies"] = json!({"devopt":"1.0.0"});
        }
        if name == "devdep" {
            dep["optionalDependencies"] = json!({"opt-and-dev":"1.0.0"});
        }
        fs::write(dir.join("package.json"), dep.to_string()).unwrap();
        lock["packages"][location] = json!({
            "version":"1.0.0",
            "hasInstallScript":true,
            "resolved":format!("https://registry.npmjs.org/{name}/-/{name}-1.0.0.tgz"),
            "integrity":"sha1-2jmj7l5rSw0yVb/vlWAYkK/YBwk="
        });
    }
    lock["packages"][""] = pkg.clone();
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
    let report = Arborist::new(root)
        .rebuild(
            ReifyOptions {
                strict_allow_scripts: true,
                ..Default::default()
            },
            &[],
        )
        .unwrap();
    assert_eq!(report.scripts_run.len(), expected.len());
    for (name, flags) in expected {
        let location = format!("node_modules/{name}");
        assert!(report
            .scripts_run
            .contains(&(location.clone(), "postinstall".into())));
        assert_eq!(
            fs::read_to_string(root.join(location).join("env")).unwrap(),
            flags,
            "{name}"
        );
    }
}

// npm/cli 7acc3775 test/arborist/rebuild.js "verify dep flags in script
// environments". An extraneous installed node still has all reset bits.
#[test]
fn extraneous_rebuild_does_not_export_the_overlap_flag() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let child = root.join("node_modules/orphan");
    fs::create_dir_all(&child).unwrap();
    fs::write(root.join("package.json"), r#"{"name":"project"}"#).unwrap();
    let pkg = json!({
        "name":"orphan","version":"1.0.0",
        "scripts":{"postinstall":"node env.js"}
    });
    fs::write(child.join("package.json"), pkg.to_string()).unwrap();
    fs::write(
        child.join("env.js"),
        r#"
const flags = ['dev', 'optional', 'dev_optional', 'peer']
const enabled = flags.filter(name => process.env['npm_package_' + name])
require('node:fs').writeFileSync('env', enabled.join(','))
"#,
    )
    .unwrap();
    // Only the synthetic child above is present in the temporary tree.
    Arborist::new(root)
        .with_allow_all_scripts(true)
        .rebuild(ReifyOptions::default(), &[])
        .unwrap();
    let flags = fs::read_to_string(child.join("env")).unwrap();
    assert_eq!(flags, "dev,optional,peer");
}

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

// npm/cli 7acc3775 test/arborist/rebuild.js "verify dep flags in script
// environments", extended to aliases sharing a single node.target.
#[cfg(unix)]
#[test]
fn rebuild_exports_the_shared_targets_flags_for_every_link() {
    for prod in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let child = root.join("lib");
        let modules = root.join("node_modules");
        fs::create_dir(&child).unwrap();
        fs::create_dir(&modules).unwrap();
        let mut pkg = json!({
            "name":"project",
            "devDependencies":{"dev":"file:lib"},
            "optionalDependencies":{"opt":"file:lib"}
        });
        if prod {
            pkg["dependencies"] = json!({"prod":"file:lib"});
            std::os::unix::fs::symlink("../lib", modules.join("prod")).unwrap();
        }
        for name in ["dev", "opt"] {
            std::os::unix::fs::symlink("../lib", modules.join(name)).unwrap();
        }
        fs::write(root.join("package.json"), pkg.to_string()).unwrap();
        let lib = json!({
            "name":"lib","version":"1.0.0",
            "scripts":{"postinstall":"node env.js"}
        });
        fs::write(child.join("package.json"), lib.to_string()).unwrap();
        fs::write(
            child.join("env.js"),
            r#"
const flags = ['dev', 'optional', 'dev_optional', 'peer']
const enabled = flags.filter(name => process.env['npm_package_' + name])
require('node:fs').appendFileSync('env', enabled.join(',') + '|')
"#,
        )
        .unwrap();
        Arborist::new(root)
            .with_allow_all_scripts(true)
            .rebuild(ReifyOptions::default(), &[])
            .unwrap();
        let env = fs::read_to_string(child.join("env")).unwrap();
        let expected = if prod {
            "|||"
        } else {
            "dev_optional|dev_optional|"
        };
        assert_eq!(env, expected);
    }
}

// npm/cli 7acc3775 lib/arborist/rebuild.js reads path, resolved and
// integrity from node.target, independently of a Link's file: policy key.
#[cfg(unix)]
#[test]
fn local_link_scripts_see_the_physical_manifest_and_null_sources() {
    let tmp = tempfile::tempdir().unwrap();
    // process.cwd() resolves macOS's /var -> /private/var alias.
    let root = tmp.path().canonicalize().unwrap();
    let child = root.join("lib");
    fs::create_dir(&child).unwrap();
    fs::create_dir(root.join("node_modules")).unwrap();
    std::os::unix::fs::symlink("../lib", root.join("node_modules/lib")).unwrap();
    let pkg = json!({"name":"project","dependencies":{"lib":"file:lib"}});
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    let lib = json!({
        "name":"lib","version":"1.0.0",
        "scripts":{"postinstall":"node env.js"}
    });
    fs::write(child.join("package.json"), lib.to_string()).unwrap();
    fs::write(
        child.join("env.js"),
        r#"
const env = process.env
const parent = require('node:path').dirname(env.npm_package_json)
const values = [parent === process.cwd(), env.npm_package_resolved, env.npm_package_integrity]
require('node:fs').writeFileSync('env', values.join('|'))
"#,
    )
    .unwrap();
    Arborist::new(root)
        .with_allow_all_scripts(true)
        .rebuild(ReifyOptions::default(), &[])
        .unwrap();
    let env = fs::read_to_string(child.join("env")).unwrap();
    assert_eq!(env, "true|null|null");
}

// npm/cli 7acc3775 lib/arborist/rebuild.js sortNodes and buildQueues.
// A workspace dependency and a root dependency both have depth one.
#[cfg(unix)]
#[test]
fn lifecycle_queue_orders_workspace_dependencies_by_physical_depth() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let member = "a-node_modules/site";
    let workspace_dep = "a-node_modules/site/node_modules/a";
    let root_dep = "node_modules/z";
    let pkg = json!({"name":"project","workspaces":[member],"dependencies":{"z":"1"}});
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    for (location, name) in [(workspace_dep, "a"), (root_dep, "z")] {
        let dir = root.join(location);
        fs::create_dir_all(&dir).unwrap();
        let manifest = json!({
            "name":name,"version":"1.0.0","scripts":{"postinstall":"node hook.js"}
        });
        fs::write(dir.join("package.json"), manifest.to_string()).unwrap();
        fs::write(dir.join("hook.js"), "").unwrap();
    }
    let site = json!({"name":"site","version":"1.0.0","dependencies":{"a":"1"}});
    fs::write(root.join(member).join("package.json"), site.to_string()).unwrap();
    std::os::unix::fs::symlink("../a-node_modules/site", root.join("node_modules/site")).unwrap();
    let report = Arborist::new(root)
        .with_allow_all_scripts(true)
        .rebuild(ReifyOptions::default(), &[])
        .unwrap();
    let order: Vec<_> = report
        .scripts_run
        .iter()
        .map(|(loc, _)| loc.as_str())
        .collect();
    assert_eq!(order, [workspace_dep, root_dep]);
}

// npm/cli 7acc3775 test/arborist/rebuild.js "rebuild node-gyp
// dependencies lacking both preinstall and install scripts". Inspect the
// same source environment through a local hook without requiring node-gyp.
#[test]
fn rebuild_without_lock_exports_null_sources() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let child = root.join("node_modules/dep");
    fs::create_dir_all(&child).unwrap();
    let pkg = json!({"name":"project","devDependencies":{"dep":"1"}});
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    let dep = json!({
        "name":"dep","version":"1.0.0","scripts":{"install":"node env.js"}
    });
    fs::write(child.join("package.json"), dep.to_string()).unwrap();
    fs::write(
        child.join("env.js"),
        r#"
const env = process.env
const values = [env.npm_package_resolved, env.npm_package_integrity, env.npm_package_dev]
require('node:fs').writeFileSync('env', values.join('|'))
"#,
    )
    .unwrap();
    Arborist::new(root)
        .with_allow_all_scripts(true)
        .rebuild(ReifyOptions::default(), &[])
        .unwrap();
    let env = fs::read_to_string(child.join("env")).unwrap();
    assert_eq!(env, "null|null|1");
}

// npm/cli 7acc3775 lib/arborist/rebuild.js #loadDefaultNodes and
// test/arborist/rebuild.js "verify dep flags in script environments".
// A standalone rebuild has no reify diff to prune an installed package.
#[test]
fn rebuild_omit_preserves_installed_nodes_and_script_policy() {
    for (field, flag) in [
        ("devDependencies", "dev"),
        ("optionalDependencies", "optional"),
        ("peerDependencies", "peer"),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let child = root.join("node_modules/dep");
        fs::create_dir_all(&child).unwrap();
        let pkg = json!({"name":"project",(field):{"dep":"1"}});
        fs::write(root.join("package.json"), pkg.to_string()).unwrap();
        let dep = json!({
            "name":"dep","version":"1.0.0","scripts":{"postinstall":"node env.js"}
        });
        fs::write(child.join("package.json"), dep.to_string()).unwrap();
        fs::write(
            child.join("env.js"),
            r#"
const env = process.env
const flags = ['dev', 'optional', 'peer'].filter(f => env['npm_package_' + f])
if (flags.includes('dev') && env.NODE_ENV !== 'production') process.exit(1)
require('node:fs').writeFileSync('env', flags.join(','))
"#,
        )
        .unwrap();
        let options = ReifyOptions {
            omit: modpkg_arborist::Flags {
                dev: flag == "dev",
                optional: flag == "optional",
                peer: flag == "peer",
                ..Default::default()
            },
            ..Default::default()
        };
        let arb = Arborist::new(root);
        let blocked = arb.rebuild(options, &[]).unwrap();
        assert!(blocked.scripts_run.is_empty());
        assert!(!child.join("env").exists());
        let approved = arb.with_allow_all_scripts(true);
        let report = approved.rebuild(options, &[]).unwrap();
        assert_eq!(report.scripts_run.len(), 1);
        assert_eq!(fs::read_to_string(child.join("env")).unwrap(), flag);
    }
}

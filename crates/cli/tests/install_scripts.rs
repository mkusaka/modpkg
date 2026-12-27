//! Read-only fixtures translated from npm/cli test/lib/commands/approve-scripts.js,
//! deny-scripts.js, and install-scripts.js.
use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};

fn fixture() -> tempfile::TempDir {
    let tmp = tempfile::tempdir().unwrap();
    let root =
        json!({"name":"host","dependencies":{"canvas":"*","@scope/pkg":"1","no-script":"1"}});
    let mut lock = json!({"lockfileVersion":3,"requires":true,"packages":{"":root}});
    fs::write(tmp.path().join("package.json"), root.to_string()).unwrap();
    for name in ["canvas", "@scope/pkg", "no-script"] {
        let loc = format!("node_modules/{name}");
        let dir = tmp.path().join(&loc);
        fs::create_dir_all(&dir).unwrap();
        let mut pkg = json!({"name":name,"version":"1.0.0"});
        if name == "canvas" {
            pkg["scripts"] = json!({"install":"echo blocked > SCRIPT_RAN"});
        }
        if name == "@scope/pkg" {
            fs::write(dir.join("binding.gyp"), "{}").unwrap();
        }
        let base = name.rsplit('/').next().unwrap();
        lock["packages"][&loc] = json!({"version":"1.0.0","resolved":format!("https://registry.example/{name}/-/{base}-1.0.0.tgz")});
        fs::write(dir.join("package.json"), pkg.to_string()).unwrap();
    }
    fs::write(tmp.path().join("package-lock.json"), lock.to_string()).unwrap();
    tmp
}

fn run(root: &Path, args: &[&str]) -> Value {
    let output = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .args(args)
        .arg("--json")
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    assert!(!root.join("node_modules/canvas/SCRIPT_RAN").exists());
    serde_json::from_slice(&output.stdout).unwrap()
}
fn policy(root: &Path) -> Value {
    serde_json::from_slice::<Value>(&fs::read(root.join("package.json")).unwrap()).unwrap()["allowScripts"].clone()
}

#[test]
fn pending_approvals_deny_wins_and_no_scripts_are_executed() {
    let project = fixture();
    let root = project.path();
    let pending = run(root, &["install-scripts", "ls", "--ignore-scripts"]);
    assert_eq!(pending["allowScripts"].as_array().unwrap().len(), 2);
    assert_eq!(
        pending,
        run(root, &["approve-scripts", "--allow-scripts-pending"])
    );
    assert_eq!(policy(root), Value::Null);
    run(root, &["approve-scripts", "canvas@^1"]);
    assert_eq!(policy(root), json!({"canvas@1.0.0":true}));
    run(root, &["install-scripts", "deny", "canvas"]);
    run(root, &["install-scripts", "approve", "canvas"]);
    assert_eq!(policy(root), json!({"canvas":false}));
    run(root, &["approve-scripts", "--all"]);
    assert_eq!(
        policy(root),
        json!({"canvas":false,"@scope/pkg@1.0.0":true})
    );
    assert_eq!(
        run(root, &["install-scripts", "list"]),
        json!({"allowScripts":[]})
    );
    run(root, &["deny-scripts", "@scope/pkg@1.0.0"]);
    assert_eq!(policy(root), json!({"canvas":false,"@scope/pkg":false}));
}

#[test]
fn no_pin_and_prune_dry_run() {
    let project = fixture();
    let root = project.path();
    run(
        root,
        &[
            "approve-scripts",
            "--no-allow-scripts-pin",
            "canvas",
            "no-script",
        ],
    );
    assert_eq!(policy(root), json!({"canvas":true,"no-script":true}));
    let dry = run(root, &["install-scripts", "prune", "--dry-run"]);
    assert_eq!(
        dry["allowScripts"]["removed"],
        json!([{"key":"no-script","reason":"no-scripts","value":true}])
    );
    assert_eq!(policy(root)["no-script"], true);
    let file = root.join("package.json");
    let bytes = fs::read(&file).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .env("npm_config_dry_run", "true")
        .args(["install-scripts", "prune", "--json"])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    assert_eq!(
        serde_json::from_slice::<Value>(&output.stdout).unwrap(),
        dry
    );
    assert_eq!(fs::read(&file).unwrap(), bytes);
    fs::write(root.join(".npmrc"), "dry-run=true\n").unwrap();
    assert_eq!(run(root, &["install-scripts", "prune"]), dry);
    assert_eq!(fs::read(&file).unwrap(), bytes);
    run(root, &["install-scripts", "prune", "--no-dry-run"]);
    assert_eq!(policy(root), json!({"canvas":true}));
}

#[test]
fn unmatched_argument_is_atomic_and_manifest_cannot_forge_registry_identity() {
    let project = fixture();
    let root = project.path();
    let dir = root.join("node_modules/canvas");
    fs::write(dir.join("package.json"),json!({"name":"forged","version":"1.0.0","scripts":{"install":"echo blocked > SCRIPT_RAN"}}).to_string()).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .args(["approve-scripts", "canvas", "forged"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("ENOMATCH"));
    assert_eq!(policy(root), Value::Null);
    assert!(!dir.join("SCRIPT_RAN").exists());
}

#[test]
fn versioned_denial_blocks_approval_until_reviewed() {
    let project = fixture();
    let root = project.path();
    let manifest = root.join("package.json");
    let mut pkg: Value = serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
    pkg["allowScripts"] = json!({"canvas@0.1.0":false});
    fs::write(&manifest, pkg.to_string()).unwrap();
    let result = run(root, &["approve-scripts", "canvas"]);
    assert_eq!(result["allowScripts"][0]["changes"], json!([]));
    assert_eq!(policy(root), json!({"canvas@0.1.0":false}));
    run(root, &["install-scripts", "prune"]);
    assert!(policy(root).is_null());
    run(root, &["approve-scripts", "canvas"]);
    assert_eq!(policy(root), json!({"canvas@1.0.0":true}));
}

#[test]
fn missing_resolved_url_uses_only_the_dependency_name() {
    let project = fixture();
    let root = project.path();
    let lock_path = root.join("package-lock.json");
    let mut lock: Value = serde_json::from_slice(&fs::read(&lock_path).unwrap()).unwrap();
    lock["packages"]["node_modules/canvas"]
        .as_object_mut()
        .unwrap()
        .shift_remove("resolved");
    fs::write(lock_path, lock.to_string()).unwrap();
    run(root, &["approve-scripts", "canvas"]);
    assert_eq!(policy(root), json!({"canvas":true}));
    let listed = run(root, &["install-scripts", "ls"]);
    assert_eq!(listed["allowScripts"].as_array().unwrap().len(), 1);
}

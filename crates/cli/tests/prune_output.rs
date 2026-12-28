//! npm/cli lib/utils/reify-output.js applied to a local prune transaction.
use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};

fn fixture() -> tempfile::TempDir {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let package = json!({"name":"host","version":"1.0.0","dependencies":{"keep":"1.0.0"}});
    fs::write(root.join("package.json"), package.to_string()).unwrap();
    let mut packages = json!({"":package});
    for (name, version) in [("keep", "1.0.0"), ("@scope/unused", "2.3.4")] {
        let location = format!("node_modules/{name}");
        let dir = root.join(&location);
        fs::create_dir_all(&dir).unwrap();
        let info = json!({"name":name,"version":version,"funding":"https://example.invalid"});
        fs::write(dir.join("package.json"), info.to_string()).unwrap();
        packages[location] = info;
    }
    let lock = json!({"name":"host","version":"1.0.0","lockfileVersion":3,"packages":packages});
    fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
    temp
}

fn prune(root: &Path, flags: &[&str]) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .env_remove("NPM_CONFIG_FUND")
        .env_remove("npm_config_fund")
        .args(["prune", "--offline", "--no-audit"])
        .args(flags)
        .output()
        .unwrap();
    assert!(out.status.success(), "{flags:?}: {out:?}");
    String::from_utf8(out.stdout).unwrap().replace("\r\n", "\n")
}

#[test]
fn prune_reports_removed_package_identity_before_and_after_retirement() {
    let temp = fixture();
    let root = temp.path();
    let lock = root.join("package-lock.json");
    let original = fs::read(&lock).unwrap();
    let unused = root.join("node_modules").join("@scope").join("unused");
    let report = |args: &[&str]| serde_json::from_str::<Value>(&prune(root, args)).unwrap();
    let plan = report(&["--dry-run", "--json=true"]);
    if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
        let output = Command::new("node")
            .current_dir(root)
            .env_remove("NPM_CONFIG_FUND")
            .env_remove("npm_config_fund")
            .env("npm_config_cache", root.join("cache"))
            .env("npm_config_update_notifier", "false")
            .arg(oracle)
            .args([
                "prune",
                "--offline",
                "--no-audit",
                "--ignore-scripts",
                "--dry-run",
                "--json=true",
            ])
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        assert_eq!(
            serde_json::from_slice::<Value>(&output.stdout).unwrap(),
            plan
        );
    }
    assert_eq!(plan["remove"][0]["name"], "@scope/unused");
    assert_eq!(plan["remove"][0]["version"], "2.3.4");
    let path = Path::new(plan["remove"][0]["path"].as_str().unwrap());
    assert!(path.is_absolute());
    assert_eq!(path.canonicalize().unwrap(), unused.canonicalize().unwrap());
    assert_eq!(
        plan,
        json!({
            "add":[],"added":0,"audited":0,"change":[],"changed":0,"funding":1,
            "remove":[{"name":"@scope/unused","version":"2.3.4","path":path}],"removed":1
        })
    );
    assert_eq!(report(&["--dry-run", "--json", "--no-fund"])["funding"], 0);
    assert_eq!(fs::read(&lock).unwrap(), original);
    assert!(unused.join("package.json").is_file());
    assert_eq!(report(&["--json"]), plan);
    assert!(!unused.exists());
    assert!(root.join("node_modules/keep/package.json").is_file());
    let empty = report(&["--json", "--dry-run"]);
    assert_eq!(empty["remove"], json!([]));
    assert_eq!(empty["removed"], 0);
}

#[test]
fn dry_run_and_long_output_show_names_and_versions_instead_of_paths() {
    let temp = fixture();
    let root = temp.path();
    for option in ["--dry-run", "--long"] {
        let text = prune(root, &[option]);
        assert!(
            text.starts_with("remove @scope/unused 2.3.4\n\nremoved 1 package in "),
            "{text}"
        );
        assert!(text.contains("1 package is looking for funding"));
    }
    let text = prune(root, &["--no-fund"]);
    assert!(text.starts_with("\nup to date in "), "{text}");
    assert!(!text.contains("funding"));
}

#[test]
fn silent_suppresses_output_without_changing_the_plan() {
    let temp = fixture();
    let root = temp.path();
    let unused = root.join("node_modules/@scope/unused");
    assert_eq!(prune(root, &["--silent", "--dry-run"]), "");
    assert!(unused.exists());
    assert_eq!(prune(root, &["--silent", "--json"]), "");
    assert!(!unused.exists());
}
